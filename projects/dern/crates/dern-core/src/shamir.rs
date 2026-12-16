//! M-of-N Shamir secret sharing over `GF(256)` and post-quantum recovery share
//! sealing (`X-Wing` + `XChaCha20-Poly1305` + `ML-DSA-65`).
//!
//! Splits independent secret material
//! across `N` trusted contacts (`2 <= M <= N <= 16`) using `vsss-rs` constant-time
//! arithmetic in `GF(2^8)` with the AES irreducible polynomial `0x11b`. Each
//! share carries a salted cryptographic commitment (information-theoretically
//! hiding when fewer than `M` shares are combined) and a per-share integrity
//! digest, and can be sealed to each trusted contact's X-Wing key with
//! context-bound associated data and an ML-DSA-65 signature.
//!
//! [`ShamirShare::decode`] and [`combine_shares`] also accept the shares the
//! Flutter app split in Dart: the same polynomial, field, JSON and
//! `dern-share:` text, with the commitment and the share digest hashed as
//! plain prefixed concatenations instead of a [`Transcript`]. A split always
//! produces the transcript form; shares of the two forms never combine.

use std::collections::BTreeSet;
use std::fmt;

use ml_dsa::common::getrandom::SysRng;
use ml_dsa::common::rand_core::UnwrapErr;
use serde::{Deserialize, Serialize};
use vsss_rs::subtle::ConstantTimeEq as _;
use vsss_rs::{DefaultShare, Gf256, IdentifierGf256, ParticipantIdGenerator, Polynomial};
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use crate::cert::VerifiedAccount;
use crate::crypto::{KemKey, KemPublicKey, Signer, VerifyingKey};
use crate::encoding::{Bytes, Transcript, b64, hex, sha256, unb64};
use crate::keys::DeviceId;
use crate::nsid;
use crate::records::types;
use crate::{Error, Result};

/// Minimum reconstruction threshold supported (`2`).
pub const MIN_THRESHOLD: u8 = 2;
/// Maximum share count supported (`16`).
pub const MAX_SHARES: u8 = 16;
/// Maximum secret byte length accepted by [`split_secret`].
pub const MAX_SECRET_BYTES: usize = 64 * 1024;

const SHARE_SALT_LEN: usize = 16;
const SHARE_PREFIX: &str = "dern-share:";
const FLUTTER_COMMITMENT_PREFIX: &[u8] = b"dern/v2/shamir-commit:";
const FLUTTER_SHARE_DIGEST_PREFIX: &[u8] = b"dern/v2/shamir-share:";
const RECOVERY_SHARE_KEM_INFO: &[u8] = b"dern/v2/recovery-share";

type GfShare = DefaultShare<IdentifierGf256, IdentifierGf256>;

struct ZeroizingPoly(Zeroizing<Vec<GfShare>>);

impl Polynomial<GfShare> for ZeroizingPoly {
    fn create(size_hint: usize) -> Self {
        Self(Zeroizing::new(vec![GfShare::default(); size_hint]))
    }

    fn coefficients(&self) -> &[GfShare] {
        &self.0
    }

    fn coefficients_mut(&mut self) -> &mut [GfShare] {
        &mut self.0
    }
}

#[inline]
fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    bool::from(a.ct_eq(b))
}

fn shamir_commitment(salt: &[u8], secret: &[u8]) -> [u8; 32] {
    let mut t = Transcript::new("dern/v2/shamir-commit");
    t.append("salt", salt)
        .append_u64("secretLen", secret.len() as u64)
        .append("secret", secret);
    t.digest()
}

/// How a share's commitment and digest were hashed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ShareForm {
    /// [`split_secret`]: [`Transcript`] digests.
    Transcript,
    /// The Flutter app's Dart split: `SHA-256` over a prefix and the fields
    /// concatenated, the secret length as two big-endian bytes.
    Flutter,
}

impl ShareForm {
    /// The salted commitment to `secret`, or `None` when this form cannot
    /// express its length.
    fn commitment(self, salt: &[u8], secret: &[u8]) -> Option<[u8; 32]> {
        match self {
            Self::Transcript => Some(shamir_commitment(salt, secret)),
            Self::Flutter => {
                let length = u16::try_from(secret.len()).ok()?;
                let mut input = Zeroizing::new(Vec::with_capacity(
                    FLUTTER_COMMITMENT_PREFIX.len() + salt.len() + 2 + secret.len(),
                ));
                input.extend_from_slice(FLUTTER_COMMITMENT_PREFIX);
                input.extend_from_slice(salt);
                input.extend_from_slice(&length.to_be_bytes());
                input.extend_from_slice(secret);
                Some(sha256(&input))
            }
        }
    }
}

/// The Flutter app's share digest. Every field before `data` has a fixed
/// length, so the concatenation is unambiguous.
fn flutter_share_digest(share: &ShamirShare) -> [u8; 32] {
    let mut input = Vec::with_capacity(
        FLUTTER_SHARE_DIGEST_PREFIX.len() + 3 + 32 + SHARE_SALT_LEN + share.data.as_slice().len(),
    );
    input.extend_from_slice(FLUTTER_SHARE_DIGEST_PREFIX);
    input.extend_from_slice(&[share.index, share.threshold, share.total]);
    input.extend_from_slice(share.commitment.as_slice());
    input.extend_from_slice(share.salt_share.as_slice());
    input.extend_from_slice(share.data.as_slice());
    let digest = sha256(&input);
    input.zeroize();
    digest
}

fn compute_share_digest(
    index: u8,
    threshold: u8,
    total: u8,
    commitment: &[u8],
    salt_share: &[u8],
    data: &[u8],
) -> [u8; 32] {
    let mut t = Transcript::new("dern/v2/shamir-share");
    t.append_u64("index", u64::from(index))
        .append_u64("threshold", u64::from(threshold))
        .append_u64("total", u64::from(total))
        .append("commitment", commitment)
        .append("saltShare", salt_share)
        .append("data", data);
    t.digest()
}

/// One Shamir secret share generated by [`split_secret`].
///
/// Sensitive share bytes are wiped on drop and redacted in [`fmt::Debug`].
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShamirShare {
    /// One-based share evaluation coordinate (`1..=total`).
    pub index: u8,
    /// Minimum shares required to reconstruct (`2..=total`).
    pub threshold: u8,
    /// Total shares issued in this split (`threshold..=16`).
    pub total: u8,
    /// Share bytes corresponding to the split secret.
    pub data: Bytes,
    /// Share bytes corresponding to the 16-byte hiding commitment salt.
    pub salt_share: Bytes,
    /// SHA-256 salted commitment binding the split secret without leaking it to `< threshold` shares.
    pub commitment: Bytes,
    /// Per-share SHA-256 integrity digest.
    pub share_digest: Bytes,
}

impl ShamirShare {
    /// Validates parameters and verifies the share's own integrity digest,
    /// in either the [`split_secret`] form or the Flutter app's.
    pub fn verify(&self) -> Result<()> {
        self.form().map(|_| ())
    }

    /// Validates the share and returns the form its digest was made in.
    fn form(&self) -> Result<ShareForm> {
        if self.threshold < MIN_THRESHOLD
            || self.total > MAX_SHARES
            || self.threshold > self.total
            || self.index == 0
            || self.index > self.total
        {
            return Err(Error::malformed(
                "shamir share",
                format!(
                    "invalid share parameters index={} threshold={} total={}",
                    self.index, self.threshold, self.total
                ),
            ));
        }
        if self.data.as_slice().is_empty() || self.data.as_slice().len() > MAX_SECRET_BYTES {
            return Err(Error::malformed(
                "shamir share",
                "invalid share data length",
            ));
        }
        if self.salt_share.as_slice().len() != SHARE_SALT_LEN {
            return Err(Error::malformed(
                "shamir share",
                "invalid salt share length",
            ));
        }
        if self.commitment.as_slice().len() != 32 || self.share_digest.as_slice().len() != 32 {
            return Err(Error::malformed("shamir share", "invalid digest length"));
        }
        let expected = compute_share_digest(
            self.index,
            self.threshold,
            self.total,
            self.commitment.as_slice(),
            self.salt_share.as_slice(),
            self.data.as_slice(),
        );
        if ct_eq(self.share_digest.as_slice(), &expected) {
            return Ok(ShareForm::Transcript);
        }
        // The Flutter form only has two bytes for the secret length.
        if u16::try_from(self.data.as_slice().len()).is_ok()
            && ct_eq(self.share_digest.as_slice(), &flutter_share_digest(self))
        {
            return Ok(ShareForm::Flutter);
        }
        Err(Error::Decrypt("shamir share digest mismatch"))
    }

    /// Encodes this share as `dern-share:<base64url json>` inside a [`Zeroizing`] buffer.
    #[must_use]
    pub fn encode(&self) -> Zeroizing<String> {
        let json = Zeroizing::new(serde_json::to_vec(self).expect("share serializes"));
        Zeroizing::new(format!("{SHARE_PREFIX}{}", b64(&json)))
    }

    /// Decodes and verifies a share produced by [`Self::encode`].
    pub fn decode(s: &str) -> Result<Self> {
        let body = s.trim().strip_prefix(SHARE_PREFIX).ok_or_else(|| {
            Error::malformed("shamir share", format!("must start with {SHARE_PREFIX}"))
        })?;
        let raw = Zeroizing::new(unb64(body)?);
        let share: Self =
            serde_json::from_slice(&raw).map_err(|e| Error::malformed("shamir share", e))?;
        share.verify()?;
        Ok(share)
    }
}

impl fmt::Debug for ShamirShare {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ShamirShare")
            .field("index", &self.index)
            .field("threshold", &self.threshold)
            .field("total", &self.total)
            .field("data", &"<redacted>")
            .field("salt_share", &"<redacted>")
            .field("commitment", &hex(self.commitment.as_slice()))
            .finish_non_exhaustive()
    }
}

impl Zeroize for ShamirShare {
    fn zeroize(&mut self) {
        self.index.zeroize();
        self.threshold.zeroize();
        self.total.zeroize();
        self.data.0.zeroize();
        self.salt_share.0.zeroize();
        self.commitment.0.zeroize();
        self.share_digest.0.zeroize();
    }
}

impl Drop for ShamirShare {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl ZeroizeOnDrop for ShamirShare {}

/// Splits `secret` into `total_shares` Shamir shares in `GF(256)` (`0x11b`)
/// with reconstruction threshold `threshold` (`2 <= threshold <= total_shares <= 16`).
pub fn split_secret(secret: &[u8], threshold: u8, total_shares: u8) -> Result<Vec<ShamirShare>> {
    if secret.is_empty() || secret.len() > MAX_SECRET_BYTES {
        return Err(Error::malformed(
            "shamir secret",
            format!("secret length must be 1..={MAX_SECRET_BYTES} bytes"),
        ));
    }
    if threshold < MIN_THRESHOLD || total_shares > MAX_SHARES || threshold > total_shares {
        return Err(Error::Protocol(format!(
            "invalid shamir parameters: threshold={threshold}, total={total_shares} \
             (require {MIN_THRESHOLD} <= threshold <= total <= {MAX_SHARES})"
        )));
    }

    let salt = Zeroizing::new(crate::crypto::random::<SHARE_SALT_LEN>());
    let commitment = shamir_commitment(salt.as_ref(), secret);

    let k = usize::from(threshold);
    let n = usize::from(total_shares);
    let rng = UnwrapErr(SysRng);
    let id_gen = [ParticipantIdGenerator::<IdentifierGf256>::default()];
    let mut polynomial = ZeroizingPoly::create(k);
    let mut byte_shares = Zeroizing::new(vec![GfShare::default(); n]);

    let mut share_data: Vec<Zeroizing<Vec<u8>>> = (0..n)
        .map(|_| Zeroizing::new(vec![0u8; secret.len()]))
        .collect();
    let mut share_salts: Vec<Zeroizing<[u8; SHARE_SALT_LEN]>> = (0..n)
        .map(|_| Zeroizing::new([0u8; SHARE_SALT_LEN]))
        .collect();

    for (byte_idx, &secret_byte) in secret.iter().enumerate() {
        let intercept = IdentifierGf256(Gf256(secret_byte));
        polynomial
            .fill(&intercept, rng, k)
            .map_err(|e| Error::Protocol(format!("vsss-rs polynomial fill failed: {e}")))?;
        vsss_rs::shamir::create_shares_from_polynomial_with_participant_generators_in_place(
            &polynomial,
            k,
            &id_gen,
            &mut byte_shares,
        )
        .map_err(|e| Error::Protocol(format!("vsss-rs share evaluation failed: {e}")))?;
        for (s_idx, share_buf) in share_data.iter_mut().enumerate() {
            share_buf[byte_idx] = byte_shares[s_idx].value.0.0;
        }
    }

    for (byte_idx, &salt_byte) in salt.iter().enumerate() {
        let intercept = IdentifierGf256(Gf256(salt_byte));
        polynomial
            .fill(&intercept, rng, k)
            .map_err(|e| Error::Protocol(format!("vsss-rs salt polynomial fill failed: {e}")))?;
        vsss_rs::shamir::create_shares_from_polynomial_with_participant_generators_in_place(
            &polynomial,
            k,
            &id_gen,
            &mut byte_shares,
        )
        .map_err(|e| Error::Protocol(format!("vsss-rs salt share evaluation failed: {e}")))?;
        for (s_idx, salt_buf) in share_salts.iter_mut().enumerate() {
            salt_buf[byte_idx] = byte_shares[s_idx].value.0.0;
        }
    }

    let mut shares = Vec::with_capacity(n);
    for s_idx in 0..n {
        let index = u8::try_from(s_idx + 1).expect("n <= 16");
        let digest = compute_share_digest(
            index,
            threshold,
            total_shares,
            &commitment,
            share_salts[s_idx].as_slice(),
            &share_data[s_idx],
        );
        shares.push(ShamirShare {
            index,
            threshold,
            total: total_shares,
            data: Bytes(std::mem::take(&mut *share_data[s_idx])),
            salt_share: Bytes(share_salts[s_idx].to_vec()),
            commitment: Bytes(commitment.to_vec()),
            share_digest: Bytes(digest.to_vec()),
        });
    }
    Ok(shares)
}

/// Reconstructs the secret from `shares` via Lagrange interpolation in `GF(256)`
/// (`0x11b`), verifying share digests, duplicate indices, threshold count,
/// extra-share polynomial consistency, and the salted secret commitment.
pub fn combine_shares(shares: &[ShamirShare]) -> Result<Zeroizing<Vec<u8>>> {
    let first = shares
        .first()
        .ok_or_else(|| Error::Protocol("no shamir shares provided".into()))?;
    let form = first.form()?;

    let threshold = first.threshold;
    let total = first.total;
    let data_len = first.data.as_slice().len();
    let commitment = first.commitment.as_slice();

    let mut seen_indices = BTreeSet::new();
    for share in shares {
        if share.form()? != form {
            return Err(Error::Protocol(
                "shamir shares mix the Flutter and the current formats".into(),
            ));
        }
        if share.threshold != threshold || share.total != total {
            return Err(Error::Protocol(
                "shamir shares have mismatched threshold or total count".into(),
            ));
        }
        if share.data.as_slice().len() != data_len {
            return Err(Error::Protocol(
                "shamir shares have mismatched lengths".into(),
            ));
        }
        if !ct_eq(share.commitment.as_slice(), commitment) {
            return Err(Error::Protocol(
                "shamir shares belong to different secret splits".into(),
            ));
        }
        if !seen_indices.insert(share.index) {
            return Err(Error::Protocol(format!(
                "duplicate shamir share index {}",
                share.index
            )));
        }
    }

    let k = usize::from(threshold);
    if shares.len() < k {
        return Err(Error::NotAuthorized(format!(
            "insufficient shamir shares: got {}, need {k}",
            shares.len()
        )));
    }

    let basis_shares = &shares[..k];
    let mut encoded: Zeroizing<Vec<Vec<u8>>> = Zeroizing::new(Vec::with_capacity(k));
    for share in basis_shares {
        let mut buf = Vec::with_capacity(1 + data_len + SHARE_SALT_LEN);
        buf.push(share.index);
        buf.extend_from_slice(share.data.as_slice());
        buf.extend_from_slice(share.salt_share.as_slice());
        encoded.push(buf);
    }

    let recovered = Zeroizing::new(
        Gf256::combine_bytes(encoded.as_slice())
            .map_err(|e| Error::Protocol(format!("vsss-rs combine failed: {e}")))?,
    );
    if recovered.len() != data_len + SHARE_SALT_LEN {
        return Err(Error::Protocol("vsss-rs combine length mismatch".into()));
    }
    let expected_commit = form
        .commitment(&recovered[data_len..], &recovered[..data_len])
        .ok_or(Error::Decrypt("shamir secret commitment mismatch"))?;
    if !ct_eq(&expected_commit, commitment) {
        return Err(Error::Decrypt("shamir secret commitment mismatch"));
    }

    // Verify any extra shares beyond `threshold` also lie on the exact polynomial:
    // replacing one basis share with `extra` recovers the exact same `(secret, salt)`
    // iff every byte of `extra` equals `f(extra.index)` (since all indices are non-zero).
    for extra in &shares[k..] {
        encoded[0].zeroize();
        encoded[0].push(extra.index);
        encoded[0].extend_from_slice(extra.data.as_slice());
        encoded[0].extend_from_slice(extra.salt_share.as_slice());
        let trial = Zeroizing::new(
            Gf256::combine_bytes(encoded.as_slice())
                .map_err(|e| Error::Protocol(format!("vsss-rs extra share check failed: {e}")))?,
        );
        if trial.len() != data_len + SHARE_SALT_LEN {
            return Err(Error::Protocol(
                "vsss-rs extra share combine length mismatch".into(),
            ));
        }
        if !ct_eq(&trial[..data_len], &recovered[..data_len]) {
            return Err(Error::Decrypt(
                "extra shamir share is inconsistent with polynomial",
            ));
        }
        if !ct_eq(&trial[data_len..], &recovered[data_len..]) {
            return Err(Error::Decrypt(
                "extra shamir share salt is inconsistent with polynomial",
            ));
        }
    }

    Ok(Zeroizing::new(recovered[..data_len].to_vec()))
}

/// Space/transport record holding one X-Wing + XChaCha20-Poly1305 wrapped
/// [`ShamirShare`] signed by the issuing account or device
/// (`academy.rawkode.dern.recoveryShare`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecoveryShareRecord {
    /// Lexicon type (`academy.rawkode.dern.recoveryShare`).
    #[serde(rename = "$type")]
    pub ty: String,
    /// Issuer account DID.
    pub issuer_did: String,
    /// Trusted contact recipient DID.
    pub recipient_did: String,
    /// Optional target recipient device ID (absent when sealed to the recipient's account KEM key).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recipient_device: Option<DeviceId>,
    /// One-based Shamir share index (`1..=total`).
    pub share_index: u8,
    /// Threshold required for reconstruction (`2..=total`).
    pub threshold: u8,
    /// Total shares in this generation (`threshold..=16`).
    pub total: u8,
    /// Recovery generation / epoch number (`>= 1`).
    pub generation: u64,
    /// Salted secret commitment (32 bytes).
    pub commitment: Bytes,
    /// X-Wing KEM encapsulation ciphertext (1120 bytes).
    pub enc: Bytes,
    /// XChaCha20-Poly1305 24-byte nonce.
    pub nonce: Bytes,
    /// XChaCha20-Poly1305 ciphertext sealing the serialized [`ShamirShare`].
    pub ct: Bytes,
    /// Unix timestamp in seconds when issued.
    pub created_at: u64,
    /// Issuing full device ID, or absent when signed directly by the issuer's root key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issuer_device: Option<DeviceId>,
    /// ML-DSA-65 signature over [`Self::transcript`].
    pub sig: Bytes,
}

impl RecoveryShareRecord {
    /// Deterministic record key for a recovery share record.
    #[must_use]
    pub fn rkey_for(recipient_did: &str, generation: u64, share_index: u8) -> String {
        let mut t = Transcript::new("dern/v2/recovery-share-rkey");
        t.append_str("recipientDid", recipient_did)
            .append_u64("generation", generation)
            .append_u64("shareIndex", u64::from(share_index));
        hex(&t.digest()[..16])
    }

    /// Authenticated associated data binding `(issuerDid, recipientDid, recipientDevice,
    /// shareIndex, threshold, total, generation, commitment)` into XChaCha20-Poly1305.
    #[must_use]
    pub fn aad(&self) -> Vec<u8> {
        let mut t = Transcript::new("dern/v2/recovery-share-aad");
        t.append_str("issuerDid", &self.issuer_did)
            .append_str("recipientDid", &self.recipient_did)
            .append_opt(
                "recipientDevice",
                self.recipient_device.as_ref().map(|d| d.0.as_bytes()),
            )
            .append_u64("shareIndex", u64::from(self.share_index))
            .append_u64("threshold", u64::from(self.threshold))
            .append_u64("total", u64::from(self.total))
            .append_u64("generation", self.generation)
            .append("commitment", self.commitment.as_slice());
        t.as_bytes().to_vec()
    }

    /// Length-prefixed transcript signed by the issuer's ML-DSA-65 key.
    #[must_use]
    pub fn transcript(&self) -> Transcript {
        let mut t = Transcript::new("dern/v2/recovery-share-sig");
        t.append_str("ty", &self.ty)
            .append("aad", &self.aad())
            .append("enc", self.enc.as_slice())
            .append("nonce", self.nonce.as_slice())
            .append("ct", self.ct.as_slice())
            .append_u64("createdAt", self.created_at)
            .append_opt(
                "issuerDevice",
                self.issuer_device.as_ref().map(|d| d.0.as_bytes()),
            );
        t
    }
}

/// Inputs for sealing a [`ShamirShare`] to a trusted contact via [`seal_recovery_share`].
pub struct SealRecoveryShare<'a> {
    /// Issuer account DID.
    pub issuer_did: &'a str,
    /// Issuing device ID, or `None` when signing with the issuer's root key.
    pub issuer_device: Option<&'a DeviceId>,
    /// Issuer ML-DSA-65 signer.
    pub signer: &'a dyn Signer,
    /// Trusted contact recipient DID.
    pub recipient_did: &'a str,
    /// Optional recipient device ID (or `None` when targeting the recipient's account KEM key).
    pub recipient_device: Option<&'a DeviceId>,
    /// Recipient's X-Wing public key.
    pub recipient_kem: &'a KemPublicKey,
    /// Generation / epoch number (`>= 1`).
    pub generation: u64,
    /// Unix timestamp in seconds.
    pub now: u64,
}

impl fmt::Debug for SealRecoveryShare<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SealRecoveryShare")
            .field("issuer_did", &self.issuer_did)
            .field("issuer_device", &self.issuer_device)
            .field("recipient_did", &self.recipient_did)
            .field("recipient_device", &self.recipient_device)
            .field("recipient_kem", &self.recipient_kem)
            .field("generation", &self.generation)
            .field("now", &self.now)
            .finish_non_exhaustive()
    }
}

/// Seals `share` with X-Wing + XChaCha20-Poly1305 (binding issuer DID,
/// recipient DID, share index, threshold, and generation into AAD) and signs
/// the resulting [`RecoveryShareRecord`] with ML-DSA-65.
pub fn seal_recovery_share(
    args: &SealRecoveryShare<'_>,
    share: &ShamirShare,
) -> Result<RecoveryShareRecord> {
    share.verify()?;
    if args.issuer_did.trim().is_empty() || args.recipient_did.trim().is_empty() {
        return Err(Error::malformed(
            "recovery share",
            "issuerDid and recipientDid must not be empty",
        ));
    }
    if args.generation == 0 {
        return Err(Error::Protocol(
            "recovery share generation must be at least 1".into(),
        ));
    }

    let mut rec = RecoveryShareRecord {
        ty: types::RECOVERY_SHARE.into(),
        issuer_did: args.issuer_did.into(),
        recipient_did: args.recipient_did.into(),
        recipient_device: args.recipient_device.cloned(),
        share_index: share.index,
        threshold: share.threshold,
        total: share.total,
        generation: args.generation,
        commitment: share.commitment.clone(),
        enc: Bytes::default(),
        nonce: Bytes::default(),
        ct: Bytes::default(),
        created_at: args.now,
        issuer_device: args.issuer_device.cloned(),
        sig: Bytes::default(),
    };

    let aad = rec.aad();
    let payload = Zeroizing::new(
        serde_json::to_vec(share).map_err(|e| Error::malformed("recovery share", e))?,
    );
    let (enc, nonce, ct) =
        args.recipient_kem
            .seal_xchacha(RECOVERY_SHARE_KEM_INFO, &aad, &payload)?;
    rec.enc = enc;
    rec.nonce = nonce;
    rec.ct = ct;
    rec.sig = args.signer.sign(rec.transcript().as_bytes());
    Ok(rec)
}

/// Verifies the header invariants and ML-DSA-65 signature of a
/// [`RecoveryShareRecord`] without decrypting the share payload.
pub fn verify_recovery_share_record(
    record: &RecoveryShareRecord,
    expected_issuer_did: &str,
    issuer_verifying_key: &VerifyingKey,
) -> Result<()> {
    if record.ty != nsid::RECOVERY_SHARE {
        return Err(Error::Malformed {
            what: "recovery share",
            detail: format!(
                "unexpected $type {:?}, expected {:?}",
                record.ty,
                nsid::RECOVERY_SHARE
            ),
        });
    }
    if record.issuer_did != expected_issuer_did {
        return Err(Error::NotAuthorized(format!(
            "recovery share issued by {}, expected {expected_issuer_did}",
            record.issuer_did
        )));
    }
    if record.generation == 0
        || record.threshold < MIN_THRESHOLD
        || record.total > MAX_SHARES
        || record.threshold > record.total
        || record.share_index == 0
        || record.share_index > record.total
        || record.commitment.as_slice().len() != 32
    {
        return Err(Error::malformed(
            "recovery share",
            "invalid share metadata bounds",
        ));
    }
    issuer_verifying_key.verify(
        "recovery share",
        record.transcript().as_bytes(),
        &record.sig,
    )
}

/// Verifies and decrypts a [`RecoveryShareRecord`] for `expected_recipient_did`
/// using `recipient_kem` and `issuer_verifying_key`.
pub fn open_recovery_share(
    record: &RecoveryShareRecord,
    expected_issuer_did: &str,
    expected_recipient_did: &str,
    issuer_verifying_key: &VerifyingKey,
    recipient_kem: &KemKey,
) -> Result<ShamirShare> {
    verify_recovery_share_record(record, expected_issuer_did, issuer_verifying_key)?;
    if record.recipient_did != expected_recipient_did {
        return Err(Error::NotAuthorized(format!(
            "recovery share addressed to {}, expected {expected_recipient_did}",
            record.recipient_did
        )));
    }

    let aad = record.aad();
    let plain = recipient_kem.open_xchacha(
        "recovery share",
        RECOVERY_SHARE_KEM_INFO,
        &aad,
        &record.enc,
        &record.nonce,
        record.ct.as_slice(),
    )?;
    let share: ShamirShare =
        serde_json::from_slice(&plain).map_err(|e| Error::malformed("recovery share", e))?;
    share.verify()?;

    if share.index != record.share_index
        || share.threshold != record.threshold
        || share.total != record.total
        || !ct_eq(share.commitment.as_slice(), record.commitment.as_slice())
    {
        return Err(Error::Decrypt("recovery share metadata mismatch"));
    }
    Ok(share)
}

/// Verifies and opens a [`RecoveryShareRecord`] against the issuer's verified
/// [`VerifiedAccount`] (checking either the certified device key or the root key).
pub fn open_recovery_share_from_account(
    record: &RecoveryShareRecord,
    issuer_account: &VerifiedAccount,
    expected_recipient_did: &str,
    recipient_kem: &KemKey,
) -> Result<ShamirShare> {
    let verifying_key = match &record.issuer_device {
        Some(device_id) => {
            let dev = issuer_account.device(device_id)?;
            if dev.kind != crate::keys::DeviceKind::Full {
                return Err(Error::NotAuthorized(format!(
                    "device {device_id} is not a full device and cannot issue recovery shares"
                )));
            }
            &dev.public.sign
        }
        None => &issuer_account.root,
    };
    open_recovery_share(
        record,
        &issuer_account.did,
        expected_recipient_did,
        verifying_key,
        recipient_kem,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::{AccountKeys, DeviceKeys};

    #[test]
    fn gf256_matches_aes_field_and_inverts_all_nonzero_bytes() {
        use vsss_rs::ShareIdentifier as _;

        assert_eq!(Gf256(0x57) * Gf256(0x83), Gf256(0xc1));
        assert_eq!(Gf256(0x57) * Gf256(0x13), Gf256(0xfe));
        assert_eq!(Gf256(0x00) * Gf256(0xfe), Gf256(0x00));
        for a in 1u8..=255 {
            let inv = IdentifierGf256(Gf256(a)).invert().unwrap();
            assert_eq!(Gf256(a) * inv.0, Gf256(1), "inverse failed for {a:#04x}");
        }
        assert!(IdentifierGf256(Gf256(0)).invert().is_err());
    }

    #[test]
    fn rejects_corrupted_tampered_aad_and_mixed_generation_shares() {
        let shares_gen1 = split_secret(b"top-secret-muk-32-bytes-01234567", 2, 3).unwrap();
        let shares_gen2 = split_secret(b"top-secret-muk-32-bytes-01234567", 2, 3).unwrap();

        // Mixing generations fails.
        assert!(combine_shares(&[shares_gen1[0].clone(), shares_gen2[1].clone()]).is_err());

        // Corrupted share byte fails.
        let mut corrupted = shares_gen1[1].clone();
        corrupted.data.0[0] ^= 0x01;
        assert!(combine_shares(&[shares_gen1[0].clone(), corrupted]).is_err());

        // Corrupted extra share beyond threshold also fails!
        let mut extra_bad = shares_gen1[2].clone();
        extra_bad.data.0[0] ^= 0x42;
        assert!(
            combine_shares(&[shares_gen1[0].clone(), shares_gen1[1].clone(), extra_bad]).is_err()
        );

        // Encode/decode round-trip.
        let encoded = shares_gen1[0].encode();
        let decoded = ShamirShare::decode(&encoded).unwrap();
        assert_eq!(decoded, shares_gen1[0]);

        // Seal & tamper AAD fields.
        let alice = AccountKeys::generate();
        let bob = AccountKeys::generate();
        let bob_pub = bob.account().public_key();
        let alice_vk = alice.root().verifying_key();
        let sealed = seal_recovery_share(
            &SealRecoveryShare {
                issuer_did: "did:plc:alice",
                issuer_device: None,
                signer: alice.root(),
                recipient_did: "did:plc:bob",
                recipient_device: None,
                recipient_kem: &bob_pub,
                generation: 7,
                now: 1_700_000_000,
            },
            &shares_gen1[0],
        )
        .unwrap();

        // Wrong recipient DID fails.
        assert!(
            open_recovery_share(
                &sealed,
                "did:plc:alice",
                "did:plc:carol",
                &alice_vk,
                bob.account_kem()
            )
            .is_err()
        );
        // Wrong issuer DID fails.
        assert!(
            open_recovery_share(
                &sealed,
                "did:plc:eve",
                "did:plc:bob",
                &alice_vk,
                bob.account_kem()
            )
            .is_err()
        );
        // Tampered generation fails signature and AAD.
        let mut moved_gen = sealed.clone();
        moved_gen.generation = 8;
        assert!(
            open_recovery_share(
                &moved_gen,
                "did:plc:alice",
                "did:plc:bob",
                &alice_vk,
                bob.account_kem()
            )
            .is_err()
        );
        // Wrong KEM key fails decryption.
        let eve = AccountKeys::generate();
        assert!(
            open_recovery_share(
                &sealed,
                "did:plc:alice",
                "did:plc:bob",
                &alice_vk,
                eve.account_kem()
            )
            .is_err()
        );

        // Invalid split params fail.
        assert!(split_secret(b"", 2, 3).is_err());
        assert!(split_secret(b"abc", 1, 3).is_err());
        assert!(split_secret(b"abc", 4, 3).is_err());
        assert!(split_secret(b"abc", 2, 17).is_err());
    }

    #[test]
    fn fixed_gf256_wire_compatibility_fixtures() {
        const FIXTURE_2OF3: [&str; 3] = [
            "dern-share:eyJpbmRleCI6MSwidGhyZXNob2xkIjoyLCJ0b3RhbCI6MywiZGF0YSI6IkNCajg4WjJtdE5IQk16c1ZWeTlwUmhyazV0dTFvNGZlY25CRlF5Y3IiLCJzYWx0U2hhcmUiOiI3Z29xUm1hYXV0Ny1Ham9tUm1xS3JnIiwiY29tbWl0bWVudCI6IktJbkN4V3pjWnhOTTA3MDJqV1ZwQnQ0Z1hkTXRwMUtzUTBTaG8xdFM4cFUiLCJzaGFyZURpZ2VzdCI6IkMtUGFpc1Z2Nm85YkVGT3FiZnZyeHVIQmo4OUQ4bEhrZU43eFlER2JpTTgifQ",
            "dern-share:eyJpbmRleCI6MiwidGhyZXNob2xkIjoyLCJ0b3RhbCI6MywiZGF0YSI6InZKOTFTMWItMmVfR1BBRjhIX1NILTU1b1h6SHV5N3JRZms4dkd2X0EiLCJzYWx0U2hhcmUiOiI5eWRpdWZBUVZaN1BIMXBocVBNdFpnIiwiY29tbWl0bWVudCI6IktJbkN4V3pjWnhOTTA3MDJqV1ZwQnQ0Z1hkTXRwMUtzUTBTaG8xdFM4cFUiLCJzaGFyZURpZ2VzdCI6ImgtNlltRFV5N3RyYmJVR1k2bjRBOEh2R3llOEdPcmJidEdmeFYwdjh6cnMifQ",
            "dern-share:eyJpbmRleCI6MywidGhyZXNob2xkIjoyLCJ0b3RhbCI6MywiZGF0YSI6IjBPTDcxT1lfQ3d3eU9SZGJKNzNka09MbHdaNHVHbGdqZWxvSkxiZVoiLCJzYWx0U2hhcmUiOiJDVHhhN0lLZi1WY3BISHBjOG9TNTF3IiwiY29tbWl0bWVudCI6IktJbkN4V3pjWnhOTTA3MDJqV1ZwQnQ0Z1hkTXRwMUtzUTBTaG8xdFM4cFUiLCJzaGFyZURpZ2VzdCI6IkUyMmZrZWlJc2NxdVdkQnlJVjdvMUIxRW5NZkFudjVUOGVJR2gycjFFcDQifQ",
        ];
        const FIXTURE_3OF5: [&str; 5] = [
            "dern-share:eyJpbmRleCI6MSwidGhyZXNob2xkIjozLCJ0b3RhbCI6NSwiZGF0YSI6IlhYb0N0Q3JZTXcxTnkwcDlvQVdRNFpJIiwic2FsdFNoYXJlIjoiWnV2b25WcWY3T0Z1Y19EbFltZVV5USIsImNvbW1pdG1lbnQiOiJSb0J2V1NqZzZLYUVnQjBfQTVLYnlXeGR4YnFWWGJvTlE1TFdVZVVubVFZIiwic2hhcmVEaWdlc3QiOiJHcnBhWERfdjVRc0xWRWRfRDRjQXZCRFdkSGplVkYtZ3V5eGx1ZE5TRTgwIn0",
            "dern-share:eyJpbmRleCI6MiwidGhyZXNob2xkIjozLCJ0b3RhbCI6NSwiZGF0YSI6Ik5nbWwzMnhlMlV0clZUQW0tNjVzaXZrIiwic2FsdFNoYXJlIjoiMXE1MTc2ZFA1RDFPdTgxc1BfcGNGUSIsImNvbW1pdG1lbnQiOiJSb0J2V1NqZzZLYUVnQjBfQTVLYnlXeGR4YnFWWGJvTlE1TFdVZVVubVFZIiwic2hhcmVEaWdlc3QiOiJDV2t3b0pDSnptSC1oeHFMelc3QlZSNHdraU0yODVIWWhNUklFNDdFX1l3In0",
            "dern-share:eyJpbmRleCI6MywidGhyZXNob2xkIjozLCJ0b3RhbCI6NSwiZGF0YSI6ImEzTHc2TG1WRkFRbUhnWHhEblZSMVlRIiwic2FsdFNoYXJlIjoia1dlLVZ0ajJMX1FKNGhhbGNMUG43QSIsImNvbW1pdG1lbnQiOiJSb0J2V1NqZzZLYUVnQjBfQTVLYnlXeGR4YnFWWGJvTlE1TFdVZVVubVFZIiwic2hhcmVEaWdlc3QiOiJQTnBaWTRLX3lFVkx0dkEwcDBqQWNUY3U4THFDaWZjMzBMRjBqM2R6Y3hzIn0",
            "dern-share:eyJpbmRleCI6NCwidGhyZXNob2xkIjozLCJ0b3RhbCI6NSwiZGF0YSI6ImFzVFQ4MHFrSGpvX0puVk5kV2Z1eUY0Iiwic2FsdFNoYXJlIjoiS3pYT0Y5SDBtVVJ1bjh1bEQ1NnhadyIsImNvbW1pdG1lbnQiOiJSb0J2V1NqZzZLYUVnQjBfQTVLYnlXeGR4YnFWWGJvTlE1TFdVZVVubVFZIiwic2hhcmVEaWdlc3QiOiJIWDlYRVBUNzFfQzRuaV9ZMXp5WXBMS1RNazA1MmFvNHdhTnJkWE16RXlJIn0",
            "dern-share:eyJpbmRleCI6NSwidGhyZXNob2xkIjozLCJ0b3RhbCI6NSwiZGF0YSI6Ik43LUd4Sjl2MDNWeWJVQ2FnTHpUbHlNIiwic2FsdFNoYXJlIjoiYlB3RnJxNU5VbzBweGhCc1FOY0tuZyIsImNvbW1pdG1lbnQiOiJSb0J2V1NqZzZLYUVnQjBfQTVLYnlXeGR4YnFWWGJvTlE1TFdVZVVubVFZIiwic2hhcmVEaWdlc3QiOiJNaFV6SkVWWkgxMHNmMGJxa2l5ZW0tb1Z5MWlsbkxJQjV5Y3B1YXU4dUc0In0",
        ];
        const FIXTURE_3OF3: [&str; 3] = [
            "dern-share:eyJpbmRleCI6MSwidGhyZXNob2xkIjozLCJ0b3RhbCI6MywiZGF0YSI6Im9aLW5YaTRYTWxleDJyQTZPQzRodU5paldpOGNNeERveDdWTVB5Zzg3T28iLCJzYWx0U2hhcmUiOiItSXBNaXZqNmRHcm8tbng2aU1yMGVnIiwiY29tbWl0bWVudCI6ImpycExaX3E1M3Y5eTZIdWQ2NHJZTHg1bl8xanEtVW5mcFZSWU9DbnR0Nk0iLCJzaGFyZURpZ2VzdCI6IlplN2RLblZZR1VwOHQzM05jdjZCc0tMWGhZXzI1MEVqZ3ZzdlVOTEpxdU0ifQ",
            "dern-share:eyJpbmRleCI6MiwidGhyZXNob2xkIjozLCJ0b3RhbCI6MywiZGF0YSI6IjIta1JnMlJSdEFuV3NSdFJQNFhxNXFJVnQybFd0VmFib0I2OE5JXzNxdFEiLCJzYWx0U2hhcmUiOiJaZml4V3ZBbVZLTFZjeUhuUUJZa2NnIiwiY29tbWl0bWVudCI6ImpycExaX3E1M3Y5eTZIdWQ2NHJZTHg1bl8xanEtVW5mcFZSWU9DbnR0Nk0iLCJzaGFyZURpZ2VzdCI6InZPcnJIa2l3b0x4YTlQSDlmZ2JzLXVfYUhXVVNEQWR5ak9EQzhFOU9KSlEifQ",
            "dern-share:eyJpbmRleCI6MywidGhyZXNob2xkIjozLCJ0b3RhbCI6MywiZGF0YSI6IkRoN0V1RGt1NlRJRFJzNGFjc3FuTFZmQ2dqSXI2bXRBVmNtSmY4SzRaeDgiLCJzYWx0U2hhcmUiOiJya0hPNHp2dkVfc091bTZ1LS1fak93IiwiY29tbWl0bWVudCI6ImpycExaX3E1M3Y5eTZIdWQ2NHJZTHg1bl8xanEtVW5mcFZSWU9DbnR0Nk0iLCJzaGFyZURpZ2VzdCI6IkJBcmlHOUtxRnJKV050MU9qcWdPR0ROeWp2U1ZwU0FONUFxRXpadEZmQVUifQ",
        ];
        const FIXTURE_2OF2_ZERO: [&str; 2] = [
            "dern-share:eyJpbmRleCI6MSwidGhyZXNob2xkIjoyLCJ0b3RhbCI6MiwiZGF0YSI6ImpBIiwic2FsdFNoYXJlIjoiSGp0WWRaS3Z6T2tHSTBCZGVwZTAwUSIsImNvbW1pdG1lbnQiOiJKWUZ0YVZLdTJKeDJMU3VjLU12aDZRODc5Y2VfRFQ0LU1lLUo5bXhjT0U0Iiwic2hhcmVEaWdlc3QiOiI5X0MxRUxPQmtBbkR1ZE42VTVtaWZDMVp6WDI4TVpBSzlCeVZWdDV1UjE4In0",
            "dern-share:eyJpbmRleCI6MiwidGhyZXNob2xkIjoyLCJ0b3RhbCI6MiwiZGF0YSI6IkF3Iiwic2FsdFNoYXJlIjoiUEhhdzZqOUZnOGtNUm9DNjlEVnp1USIsImNvbW1pdG1lbnQiOiJKWUZ0YVZLdTJKeDJMU3VjLU12aDZRODc5Y2VfRFQ0LU1lLUo5bXhjT0U0Iiwic2hhcmVEaWdlc3QiOiJTR2poWUF4NTk0bmdTLVJTSU41SXRxNzZfNWVfbWFPdW1IanE1VC1yMWxvIn0",
        ];

        let s2of3: Vec<ShamirShare> = FIXTURE_2OF3
            .iter()
            .map(|s| ShamirShare::decode(s).unwrap())
            .collect();
        for subset in [
            vec![s2of3[0].clone(), s2of3[1].clone()],
            vec![s2of3[0].clone(), s2of3[2].clone()],
            vec![s2of3[1].clone(), s2of3[2].clone()],
            vec![s2of3[2].clone(), s2of3[0].clone()],
            s2of3.clone(),
        ] {
            assert_eq!(
                combine_shares(&subset).unwrap().as_slice(),
                b"dern-gf256-2of3-fixture-vector"
            );
        }

        let s3of5: Vec<ShamirShare> = FIXTURE_3OF5
            .iter()
            .map(|s| ShamirShare::decode(s).unwrap())
            .collect();
        let expected_3of5 = [
            0x00, 0x01, 0x57, 0x83, 0xff, 0x13, 0xfe, 0x42, 0x00, 0x80, 0x7f, 0xaa, 0x55, 0xde,
            0xad, 0xbe, 0xef,
        ];
        for subset in [
            vec![s3of5[0].clone(), s3of5[2].clone(), s3of5[4].clone()],
            vec![s3of5[1].clone(), s3of5[3].clone(), s3of5[4].clone()],
            vec![s3of5[4].clone(), s3of5[1].clone(), s3of5[0].clone()],
            s3of5.clone(),
        ] {
            assert_eq!(combine_shares(&subset).unwrap().as_slice(), &expected_3of5);
        }

        let s3of3: Vec<ShamirShare> = FIXTURE_3OF3
            .iter()
            .map(|s| ShamirShare::decode(s).unwrap())
            .collect();
        assert_eq!(
            combine_shares(&s3of3).unwrap().as_slice(),
            b"threshold-equals-total-32bytes!!"
        );
        assert_eq!(
            combine_shares(&[s3of3[2].clone(), s3of3[0].clone(), s3of3[1].clone()])
                .unwrap()
                .as_slice(),
            b"threshold-equals-total-32bytes!!"
        );
        assert!(combine_shares(&s3of3[..2]).is_err());

        let s2of2: Vec<ShamirShare> = FIXTURE_2OF2_ZERO
            .iter()
            .map(|s| ShamirShare::decode(s).unwrap())
            .collect();
        assert_eq!(combine_shares(&s2of2).unwrap().as_slice(), &[0x00]);
    }

    #[test]
    fn threshold_equals_total_and_boundary_sizes_round_trip() {
        for (threshold, total) in [(2, 2), (3, 3), (MAX_SHARES, MAX_SHARES)] {
            let secret = vec![0x5a; 32];
            let shares = split_secret(&secret, threshold, total).unwrap();
            assert_eq!(shares.len(), usize::from(total));
            assert!(combine_shares(&shares[..usize::from(threshold) - 1]).is_err());
            let mut reversed = shares.clone();
            reversed.reverse();
            assert_eq!(combine_shares(&reversed).unwrap().as_slice(), &secret);
        }

        for secret in [
            vec![0x00],
            vec![0xff],
            vec![0x00; 32],
            vec![0xa5; MAX_SECRET_BYTES],
        ] {
            let shares = split_secret(&secret, 2, 3).unwrap();
            assert_eq!(
                combine_shares(&[shares[1].clone(), shares[2].clone()])
                    .unwrap()
                    .as_slice(),
                secret.as_slice()
            );
        }

        let oversized = vec![0u8; MAX_SECRET_BYTES + 1];
        assert!(split_secret(&oversized, 2, 3).is_err());
    }

    #[test]
    fn rejects_tampered_shares_with_recomputed_digests_and_inconsistent_extras() {
        let recompute_digest = |s: &mut ShamirShare| {
            let d = compute_share_digest(
                s.index,
                s.threshold,
                s.total,
                s.commitment.as_slice(),
                s.salt_share.as_slice(),
                s.data.as_slice(),
            );
            s.share_digest = Bytes(d.to_vec());
        };

        let shares = split_secret(b"32-byte-secret-material-for-test", 2, 4).unwrap();

        // Empty set & insufficient threshold.
        assert!(combine_shares(&[]).is_err());
        assert!(combine_shares(&shares[..1]).is_err());

        // Duplicate index.
        assert!(combine_shares(&[shares[0].clone(), shares[0].clone()]).is_err());
        assert!(
            combine_shares(&[shares[0].clone(), shares[1].clone(), shares[0].clone()]).is_err()
        );

        // Tampered data WITH recomputed valid digest triggers commitment mismatch.
        let mut tampered_data = shares[1].clone();
        tampered_data.data.0[0] ^= 0x80;
        recompute_digest(&mut tampered_data);
        assert!(tampered_data.verify().is_ok());
        assert!(combine_shares(&[shares[0].clone(), tampered_data]).is_err());

        // Tampered salt_share without and WITH recomputed valid digest.
        let mut tampered_salt_bad_digest = shares[1].clone();
        tampered_salt_bad_digest.salt_share.0[0] ^= 0x01;
        assert!(tampered_salt_bad_digest.verify().is_err());
        assert!(combine_shares(&[shares[0].clone(), tampered_salt_bad_digest]).is_err());

        let mut tampered_salt = shares[1].clone();
        tampered_salt.salt_share.0[0] ^= 0x01;
        recompute_digest(&mut tampered_salt);
        assert!(tampered_salt.verify().is_ok());
        assert!(combine_shares(&[shares[0].clone(), tampered_salt]).is_err());

        // Extra share beyond threshold with tampered data AND valid digest must be rejected.
        let mut extra_bad_data = shares[2].clone();
        extra_bad_data.data.0[3] ^= 0x55;
        recompute_digest(&mut extra_bad_data);
        assert!(extra_bad_data.verify().is_ok());
        assert!(combine_shares(&[shares[0].clone(), shares[1].clone(), extra_bad_data]).is_err());

        // Extra share beyond threshold with tampered salt_share AND valid digest must be rejected.
        let mut extra_bad_salt = shares[2].clone();
        extra_bad_salt.salt_share.0[7] ^= 0xaa;
        recompute_digest(&mut extra_bad_salt);
        assert!(extra_bad_salt.verify().is_ok());
        assert!(combine_shares(&[shares[0].clone(), shares[1].clone(), extra_bad_salt]).is_err());

        // Two extra shares with cancelling errors at x=0 (for k=2: delta_3 / (3*(3^4)) vs delta_4).
        // Even if overall 4-point interpolation canceled, pairwise consistency check rejects them!
        let mut bad_3 = shares[2].clone();
        let mut bad_4 = shares[3].clone();
        bad_3.data.0[0] ^= 0x01;
        bad_4.data.0[0] ^= 0x01;
        recompute_digest(&mut bad_3);
        recompute_digest(&mut bad_4);
        assert!(combine_shares(&[shares[0].clone(), shares[1].clone(), bad_3, bad_4]).is_err());

        // Mismatched threshold / total / lengths / commitment.
        let other = split_secret(b"32-byte-secret-material-for-test", 3, 4).unwrap();
        assert!(combine_shares(&[shares[0].clone(), other[1].clone()]).is_err());
        let shorter = split_secret(b"short-secret", 2, 4).unwrap();
        assert!(combine_shares(&[shares[0].clone(), shorter[1].clone()]).is_err());

        // Malformed share parameters fail verify().
        let mut zero_idx = shares[0].clone();
        zero_idx.index = 0;
        assert!(zero_idx.verify().is_err());
        let mut oob_idx = shares[0].clone();
        oob_idx.index = 5;
        assert!(oob_idx.verify().is_err());
        let mut bad_thresh = shares[0].clone();
        bad_thresh.threshold = 1;
        assert!(bad_thresh.verify().is_err());
        let mut bad_total = shares[0].clone();
        bad_total.total = MAX_SHARES + 1;
        assert!(bad_total.verify().is_err());
        let mut thresh_gt_total = shares[0].clone();
        thresh_gt_total.threshold = 5;
        assert!(thresh_gt_total.verify().is_err());
        let mut empty_data = shares[0].clone();
        empty_data.data = Bytes(vec![]);
        assert!(empty_data.verify().is_err());
        let mut oversized_data = shares[0].clone();
        oversized_data.data = Bytes(vec![0u8; MAX_SECRET_BYTES + 1]);
        assert!(oversized_data.verify().is_err());
        let mut bad_salt_len = shares[0].clone();
        bad_salt_len.salt_share = Bytes(vec![1; 15]);
        assert!(bad_salt_len.verify().is_err());
        let mut bad_commit_len = shares[0].clone();
        bad_commit_len.commitment = Bytes(vec![1; 31]);
        assert!(bad_commit_len.verify().is_err());
        let mut bad_digest_len = shares[0].clone();
        bad_digest_len.share_digest = Bytes(vec![1; 31]);
        assert!(bad_digest_len.verify().is_err());

        // Debug redacts sensitive fields and zeroize clears buffers.
        let dbg = format!("{:?}", shares[0]);
        assert!(dbg.contains("<redacted>"));
        let mut to_wipe = shares[0].clone();
        to_wipe.zeroize();
        assert_eq!(to_wipe.index, 0);
        assert_eq!(to_wipe.data.0, [] as [u8; 0]);
        assert_eq!(to_wipe.salt_share.0, [] as [u8; 0]);
        assert_eq!(to_wipe.commitment.0, [] as [u8; 0]);
        assert_eq!(to_wipe.share_digest.0, [] as [u8; 0]);
    }

    #[test]
    fn seal_open_from_account_and_device_binding_round_trip() {
        use crate::cert::{self, AccountRecords};
        use crate::keys::DeviceKind;

        let alice_acct = AccountKeys::generate();
        let alice_dev = DeviceKeys::generate();
        let alice_did = "did:plc:alice";
        let alice_recs = AccountRecords {
            root: Some(cert::sign_root(alice_did, &alice_acct, 10)),
            root_rotations: vec![],
            devices: vec![
                cert::certify_device(
                    alice_did,
                    alice_acct.root(),
                    &alice_dev.public(),
                    "laptop",
                    DeviceKind::Full,
                    10,
                )
                .unwrap(),
            ],
            revocations: vec![],
        };
        let alice_verified =
            cert::VerifiedAccount::verify(alice_did, &alice_recs, None, &BTreeSet::new()).unwrap();

        let bob_acct = AccountKeys::generate();
        let bob_dev = DeviceKeys::generate();
        let bob_dev_id = bob_dev.id();
        let bob_did = "did:plc:bob";

        let shares = split_secret(b"recovery-muk-32-bytes-0123456789", 2, 3).unwrap();
        let rkey_1 = RecoveryShareRecord::rkey_for(bob_did, 4, shares[0].index);
        assert_eq!(
            rkey_1,
            RecoveryShareRecord::rkey_for(bob_did, 4, shares[0].index)
        );
        assert_ne!(
            rkey_1,
            RecoveryShareRecord::rkey_for(bob_did, 5, shares[0].index)
        );

        let sealed = seal_recovery_share(
            &SealRecoveryShare {
                issuer_did: alice_did,
                issuer_device: Some(&alice_dev.id()),
                signer: alice_dev.signer(),
                recipient_did: bob_did,
                recipient_device: Some(&bob_dev_id),
                recipient_kem: &bob_dev.public().kem,
                generation: 4,
                now: 1_700_000_200,
            },
            &shares[0],
        )
        .unwrap();

        let opened =
            open_recovery_share_from_account(&sealed, &alice_verified, bob_did, bob_dev.kem_key())
                .unwrap();
        assert_eq!(opened, shares[0]);

        // Wrong recipient KEM (bob's account KEM instead of device KEM) fails AEAD decryption.
        assert!(
            open_recovery_share_from_account(
                &sealed,
                &alice_verified,
                bob_did,
                bob_acct.account_kem(),
            )
            .is_err()
        );

        // Tampered ciphertext / signature / commitment rejected.
        let mut bad_ct = sealed.clone();
        bad_ct.ct.0[0] ^= 0xff;
        assert!(
            open_recovery_share_from_account(&bad_ct, &alice_verified, bob_did, bob_dev.kem_key())
                .is_err()
        );

        let mut bad_commit = sealed.clone();
        bad_commit.commitment.0[0] ^= 0x01;
        assert!(
            open_recovery_share_from_account(
                &bad_commit,
                &alice_verified,
                bob_did,
                bob_dev.kem_key(),
            )
            .is_err()
        );
    }

    #[test]
    fn machine_device_cannot_issue_recovery_share() {
        use crate::cert::{self, AccountRecords};
        use crate::keys::DeviceKind;

        let alice_acct = AccountKeys::generate();
        let alice_dev = DeviceKeys::generate();
        let alice_did = "did:plc:alice";
        let bob_did = "did:plc:bob";
        let bob_dev = DeviceKeys::generate();
        let bob_dev_id = bob_dev.id();
        let shares = split_secret(b"recovery-muk-32-bytes-0123456789", 2, 3).unwrap();
        let alice_cert = cert::certify_device(
            alice_did,
            alice_acct.root(),
            &alice_dev.public(),
            "laptop",
            DeviceKind::Full,
            10,
        )
        .unwrap();
        let machine_dev = DeviceKeys::generate();
        let machine_cert = cert::certify_device(
            alice_did,
            alice_acct.root(),
            &machine_dev.public(),
            "ci",
            DeviceKind::Machine,
            1,
        )
        .unwrap();
        let alice_with_machine = VerifiedAccount::verify(
            alice_did,
            &AccountRecords {
                root: Some(cert::sign_root(alice_did, &alice_acct, 1)),
                devices: vec![alice_cert, machine_cert],
                revocations: vec![],
                root_rotations: vec![],
            },
            None,
            &BTreeSet::new(),
        )
        .unwrap();
        let from_machine = seal_recovery_share(
            &SealRecoveryShare {
                issuer_did: alice_did,
                issuer_device: Some(&machine_dev.id()),
                signer: machine_dev.signer(),
                recipient_did: bob_did,
                recipient_device: Some(&bob_dev_id),
                recipient_kem: &bob_dev.public().kem,
                generation: 4,
                now: 1_700_000_200,
            },
            &shares[0],
        )
        .unwrap();
        assert!(matches!(
            open_recovery_share_from_account(
                &from_machine,
                &alice_with_machine,
                bob_did,
                bob_dev.kem_key(),
            ),
            Err(Error::NotAuthorized(_))
        ));
    }
}
