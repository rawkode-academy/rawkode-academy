//! Post-quantum cryptographic primitives behind small traits.
//!
//! Private keys sit behind [`Signer`] and [`Opener`] so that a hardware-backed
//! implementation can replace the in-memory one without touching protocol code.
//!
//! * Signatures: **ML-DSA-65** (FIPS 204), hedged/randomized via [`Signer`]
//!   for fault-injection resilience, with a deterministic helper retained for
//!   known-answer tests; always bound to the context string `dern/v1`. No
//!   classical signatures are used anywhere.
//! * Key encapsulation: **X-Wing** (`ML-KEM-768` + X25519, IETF draft 06). It
//!   stays secure while either component holds, so a break of X25519 alone
//!   changes nothing.
//! * Public-key encryption: X-Wing KEM, then HKDF-SHA256 over the shared
//!   secret, the KEM ciphertext and the caller's context, then
//!   ChaCha20-Poly1305 with the derived single-use key.
//! * Symmetric encryption: XChaCha20-Poly1305 with random 192-bit nonces and
//!   256-bit keys, which keep 128-bit security against Grover's algorithm.

use chacha20poly1305::aead::{Aead as _, KeyInit as _, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Nonce, XChaCha20Poly1305, XNonce};
use hkdf::Hkdf;
use ml_dsa::{EncodedSignature, EncodedVerifyingKey, MlDsa65, Seed};
use rand::RngCore as _;
use rand::rngs::OsRng;
use sha2::Sha256;
use x_wing::{Decapsulate as _, Decapsulator as _, Encapsulate as _, KeyExport as _};
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use crate::encoding::{Bytes, b64};
use crate::{Error, Result};

/// ML-DSA context string bound into every Dern signature.
const SIGNATURE_CONTEXT: &[u8] = b"dern/v1";

/// Fills a fresh array from the operating system's CSPRNG.
#[must_use]
pub fn random<const N: usize>() -> [u8; N] {
    let mut out = [0u8; N];
    OsRng.fill_bytes(&mut out);
    out
}

/// A 32-byte symmetric key that is wiped on drop.
#[derive(Clone, Zeroize, ZeroizeOnDrop, PartialEq, Eq)]
pub struct SymmetricKey([u8; 32]);

impl SymmetricKey {
    /// Generates a fresh random key.
    #[must_use]
    pub fn generate() -> Self {
        Self(random())
    }

    /// Wraps existing key bytes.
    #[must_use]
    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    /// Exposes the raw key bytes.
    #[must_use]
    pub fn expose(&self) -> &[u8; 32] {
        &self.0
    }

    /// Derives a subkey with HKDF-SHA256 for the given context.
    #[must_use]
    pub fn derive(&self, context: &[u8]) -> Self {
        let hk = Hkdf::<Sha256>::new(None, &self.0);
        let mut out = Zeroizing::new([0u8; 32]);
        hk.expand(context, out.as_mut())
            .expect("32 bytes is a valid HKDF length");
        Self(*out)
    }

    /// Encrypts with XChaCha20-Poly1305 under a random nonce. Returns
    /// `(nonce, ciphertext)`.
    #[must_use]
    pub fn seal(&self, aad: &[u8], plaintext: &[u8]) -> (Bytes, Bytes) {
        let nonce: [u8; 24] = random();
        let ct = XChaCha20Poly1305::new((&self.0).into())
            .encrypt(
                XNonce::from_slice(&nonce),
                Payload {
                    msg: plaintext,
                    aad,
                },
            )
            .expect("XChaCha20-Poly1305 encryption cannot fail for in-memory buffers");
        (Bytes::from(nonce), Bytes(ct))
    }

    /// Decrypts and authenticates XChaCha20-Poly1305 ciphertext.
    pub fn open(
        &self,
        what: &'static str,
        nonce: &Bytes,
        aad: &[u8],
        ct: &[u8],
    ) -> Result<Zeroizing<Vec<u8>>> {
        let nonce: [u8; 24] = nonce.to_array("nonce")?;
        XChaCha20Poly1305::new((&self.0).into())
            .decrypt(XNonce::from_slice(&nonce), Payload { msg: ct, aad })
            .map(Zeroizing::new)
            .map_err(|_| Error::Decrypt(what))
    }
}

impl std::fmt::Debug for SymmetricKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SymmetricKey(..)")
    }
}

/// An ML-DSA-65 public key (1952 bytes).
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct VerifyingKey(Bytes);

impl VerifyingKey {
    /// Parses a public key from wire bytes.
    pub fn from_bytes(bytes: &Bytes) -> Result<Self> {
        EncodedVerifyingKey::<MlDsa65>::try_from(bytes.as_slice())
            .map_err(|_| Error::malformed("ML-DSA-65 public key", "wrong length"))?;
        Ok(Self(bytes.clone()))
    }

    /// Verifies `sig` over `msg`, naming `what` in the error.
    pub fn verify(&self, what: &'static str, msg: &[u8], sig: &Bytes) -> Result<()> {
        let vk = EncodedVerifyingKey::<MlDsa65>::try_from(self.0.as_slice())
            .map_err(|_| Error::BadSignature(what))?;
        let vk = ml_dsa::VerifyingKey::<MlDsa65>::decode(&vk);
        let sig = EncodedSignature::<MlDsa65>::try_from(sig.as_slice())
            .map_err(|_| Error::BadSignature(what))?;
        let sig = ml_dsa::Signature::<MlDsa65>::decode(&sig).ok_or(Error::BadSignature(what))?;
        if vk.verify_with_context(msg, SIGNATURE_CONTEXT, &sig) {
            Ok(())
        } else {
            Err(Error::BadSignature(what))
        }
    }

    /// Returns the wire form.
    #[must_use]
    pub fn to_bytes(&self) -> Bytes {
        self.0.clone()
    }

    /// Raw key bytes.
    #[must_use]
    pub fn as_slice(&self) -> &[u8] {
        self.0.as_slice()
    }
}

impl std::fmt::Debug for VerifyingKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "VerifyingKey({}..)",
            &b64(&crate::encoding::sha256(self.0.as_slice()))[..12]
        )
    }
}

/// Something that can produce ML-DSA-65 signatures.
pub trait Signer: Send + Sync {
    /// The public half of the signing key.
    fn verifying_key(&self) -> VerifyingKey;
    /// Signs `msg`.
    fn sign(&self, msg: &[u8]) -> Bytes;
}

/// An in-memory ML-DSA-65 signing key, stored as its 32-byte seed.
#[derive(Clone)]
pub struct MlDsaKey {
    seed: Zeroizing<[u8; 32]>,
    key: ml_dsa::SigningKey<MlDsa65>,
}

impl MlDsaKey {
    /// Generates a fresh key.
    #[must_use]
    pub fn generate() -> Self {
        Self::from_seed(&random())
    }

    /// Restores a key from its 32-byte seed (FIPS 204 `KeyGen_internal`).
    #[must_use]
    pub fn from_seed(seed: &[u8; 32]) -> Self {
        Self {
            seed: Zeroizing::new(*seed),
            key: ml_dsa::SigningKey::<MlDsa65>::from_seed(&Seed::from(*seed)),
        }
    }

    /// Exports the 32-byte seed. Handle with care.
    #[must_use]
    pub fn to_seed(&self) -> Zeroizing<[u8; 32]> {
        self.seed.clone()
    }

    /// Signs `msg` deterministically (FIPS 204 deterministic mode).
    ///
    /// Runtime code should sign through [`Signer::sign`], which uses FIPS 204
    /// hedged/randomized signing for fault-injection resilience; this helper
    /// exists for deterministic known-answer tests.
    #[must_use]
    pub fn sign_deterministic(&self, msg: &[u8]) -> Bytes {
        let sig = self
            .key
            .expanded_key()
            .sign_deterministic(msg, SIGNATURE_CONTEXT)
            .expect("context is under 255 bytes");
        Bytes(sig.encode().to_vec())
    }

    /// Deterministic inherent `sign` preserved for `tests/kat.rs`.
    ///
    /// Production code signs via `&dyn Signer` ([`Signer::sign`]), which uses
    /// FIPS 204 hedged/randomized signing.
    #[must_use]
    #[allow(clippy::same_name_method)] // inherent deterministic method preserved for KATs; Signer::sign is hedged
    pub fn sign(&self, msg: &[u8]) -> Bytes {
        self.sign_deterministic(msg)
    }
}

impl Signer for MlDsaKey {
    fn verifying_key(&self) -> VerifyingKey {
        VerifyingKey(Bytes(
            self.key.expanded_key().verifying_key().encode().to_vec(),
        ))
    }

    fn sign(&self, msg: &[u8]) -> Bytes {
        let mut rng = ml_dsa::common::getrandom::SysRng;
        let sig = self
            .key
            .expanded_key()
            .sign_randomized(msg, SIGNATURE_CONTEXT, &mut rng)
            .expect("context is under 255 bytes and OS RNG succeeds");
        Bytes(sig.encode().to_vec())
    }
}

impl std::fmt::Debug for MlDsaKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "MlDsaKey({:?})", self.verifying_key())
    }
}

/// An X-Wing encapsulation key (1216 bytes).
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct KemPublicKey(Bytes);

/// Output of public-key encryption: the KEM ciphertext and the AEAD
/// ciphertext.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sealed {
    /// X-Wing ciphertext (1120 bytes).
    pub enc: Bytes,
    /// ChaCha20-Poly1305 ciphertext.
    pub ct: Bytes,
}

/// Derives the single-use DEM key from an X-Wing shared secret.
fn dem_key(shared: &[u8], enc: &[u8], info: &[u8]) -> Zeroizing<[u8; 32]> {
    let hk = Hkdf::<Sha256>::new(Some(enc), shared);
    let mut key = Zeroizing::new([0u8; 32]);
    let mut ctx = Vec::with_capacity(info.len() + 16);
    ctx.extend_from_slice(b"dern/v1/kem-dem");
    ctx.extend_from_slice(info);
    hk.expand(&ctx, key.as_mut())
        .expect("32 bytes is a valid HKDF length");
    key
}

/// Derives the single-use DEM key from an X-Wing shared secret for XChaCha20-Poly1305.
fn dem_key_xchacha(shared: &[u8], enc: &[u8], info: &[u8]) -> Zeroizing<[u8; 32]> {
    let hk = Hkdf::<Sha256>::new(Some(enc), shared);
    let mut key = Zeroizing::new([0u8; 32]);
    let mut ctx = Vec::with_capacity(info.len() + 24);
    ctx.extend_from_slice(b"dern/v2/kem-xchacha-dem");
    ctx.extend_from_slice(info);
    hk.expand(&ctx, key.as_mut())
        .expect("32 bytes is a valid HKDF length");
    key
}

impl KemPublicKey {
    /// Parses a public key from wire bytes.
    pub fn from_bytes(bytes: &Bytes) -> Result<Self> {
        x_wing::EncapsulationKey::try_from(bytes.as_slice())
            .map_err(|_| Error::malformed("X-Wing public key", "invalid"))?;
        Ok(Self(bytes.clone()))
    }

    /// Returns the wire form.
    #[must_use]
    pub fn to_bytes(&self) -> Bytes {
        self.0.clone()
    }

    /// Raw key bytes.
    #[must_use]
    pub fn as_slice(&self) -> &[u8] {
        self.0.as_slice()
    }

    /// Encrypts `plaintext` to this recipient. `info` and `aad` must be
    /// supplied identically when opening.
    pub fn seal(&self, info: &[u8], aad: &[u8], plaintext: &[u8]) -> Result<Sealed> {
        let ek = x_wing::EncapsulationKey::try_from(self.0.as_slice())
            .map_err(|_| Error::malformed("X-Wing public key", "invalid"))?;
        let (enc, shared) = ek.encapsulate();
        let shared = Zeroizing::new(shared);
        Ok(seal_to(
            enc.as_slice(),
            shared.as_slice(),
            info,
            aad,
            plaintext,
        ))
    }

    /// Encrypts `plaintext` to this recipient using X-Wing KEM and
    /// XChaCha20-Poly1305 with a random 192-bit nonce, binding `info` and `aad`.
    /// Returns `(enc, nonce, ct)`.
    pub fn seal_xchacha(
        &self,
        info: &[u8],
        aad: &[u8],
        plaintext: &[u8],
    ) -> Result<(Bytes, Bytes, Bytes)> {
        let ek = x_wing::EncapsulationKey::try_from(self.0.as_slice())
            .map_err(|_| Error::malformed("X-Wing public key", "invalid"))?;
        let (enc, shared) = ek.encapsulate();
        let shared = Zeroizing::new(shared);
        let key =
            SymmetricKey::from_bytes(*dem_key_xchacha(shared.as_slice(), enc.as_slice(), info));
        let (nonce, ct) = key.seal(aad, plaintext);
        Ok((Bytes(enc.as_slice().to_vec()), nonce, ct))
    }
}

/// The DEM half of [`KemPublicKey::seal`], split out so the known-answer
/// tests can drive it with a fixed encapsulation.
fn seal_to(enc: &[u8], shared: &[u8], info: &[u8], aad: &[u8], plaintext: &[u8]) -> Sealed {
    let key = dem_key(shared, enc, info);
    let ct = ChaCha20Poly1305::new(key.as_ref().into())
        .encrypt(
            Nonce::from_slice(&[0u8; 12]),
            Payload {
                msg: plaintext,
                aad,
            },
        )
        .expect("ChaCha20-Poly1305 encryption cannot fail for in-memory buffers");
    Sealed {
        enc: Bytes(enc.to_vec()),
        ct: Bytes(ct),
    }
}

impl std::fmt::Debug for KemPublicKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "KemPublicKey({}..)",
            &b64(&crate::encoding::sha256(self.0.as_slice()))[..12]
        )
    }
}

/// Something that can open [`Sealed`] boxes addressed to its public key.
pub trait Opener: Send + Sync {
    /// The public half of the key.
    fn public_key(&self) -> KemPublicKey;
    /// Opens a [`Sealed`] box, naming `what` in errors.
    fn open(
        &self,
        what: &'static str,
        info: &[u8],
        aad: &[u8],
        sealed: &Sealed,
    ) -> Result<Zeroizing<Vec<u8>>>;
}

/// An in-memory X-Wing key pair, stored as its 32-byte seed.
#[derive(Clone)]
pub struct KemKey {
    seed: Zeroizing<[u8; 32]>,
}

impl KemKey {
    /// Generates a fresh key pair.
    #[must_use]
    pub fn generate() -> Self {
        Self::from_secret(random())
    }

    /// Restores a key pair from its 32-byte seed.
    #[must_use]
    pub fn from_secret(seed: [u8; 32]) -> Self {
        Self {
            seed: Zeroizing::new(seed),
        }
    }

    /// Exports the 32-byte seed. Handle with care.
    #[must_use]
    pub fn to_secret(&self) -> Zeroizing<[u8; 32]> {
        self.seed.clone()
    }

    fn decapsulation_key(&self) -> x_wing::DecapsulationKey {
        x_wing::DecapsulationKey::from(*self.seed)
    }

    /// Opens an X-Wing + XChaCha20-Poly1305 ciphertext produced by
    /// [`KemPublicKey::seal_xchacha`].
    pub fn open_xchacha(
        &self,
        what: &'static str,
        info: &[u8],
        aad: &[u8],
        enc: &Bytes,
        nonce: &Bytes,
        ct: &[u8],
    ) -> Result<Zeroizing<Vec<u8>>> {
        let shared = Zeroizing::new(
            self.decapsulation_key()
                .decapsulate_slice(enc.as_slice())
                .map_err(|_| Error::Decrypt(what))?,
        );
        let key =
            SymmetricKey::from_bytes(*dem_key_xchacha(shared.as_slice(), enc.as_slice(), info));
        key.open(what, nonce, aad, ct)
    }
}

impl Opener for KemKey {
    fn public_key(&self) -> KemPublicKey {
        KemPublicKey(Bytes(
            self.decapsulation_key()
                .encapsulation_key()
                .to_bytes()
                .to_vec(),
        ))
    }

    fn open(
        &self,
        what: &'static str,
        info: &[u8],
        aad: &[u8],
        sealed: &Sealed,
    ) -> Result<Zeroizing<Vec<u8>>> {
        let shared = Zeroizing::new(
            self.decapsulation_key()
                .decapsulate_slice(sealed.enc.as_slice())
                .map_err(|_| Error::Decrypt(what))?,
        );
        let key = dem_key(shared.as_slice(), sealed.enc.as_slice(), info);
        ChaCha20Poly1305::new(key.as_ref().into())
            .decrypt(
                Nonce::from_slice(&[0u8; 12]),
                Payload {
                    msg: sealed.ct.as_slice(),
                    aad,
                },
            )
            .map(Zeroizing::new)
            .map_err(|_| Error::Decrypt(what))
    }
}

impl std::fmt::Debug for KemKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "KemKey({:?})", self.public_key())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kem_dem_round_trip_and_context_binding() {
        let key = KemKey::generate();
        let sealed = key.public_key().seal(b"info", b"aad", b"secret").unwrap();
        assert_eq!(
            key.open("t", b"info", b"aad", &sealed).unwrap().as_slice(),
            b"secret"
        );
        assert!(key.open("t", b"other", b"aad", &sealed).is_err());
        assert!(key.open("t", b"info", b"other", &sealed).is_err());
        assert!(
            KemKey::generate()
                .open("t", b"info", b"aad", &sealed)
                .is_err()
        );
    }

    #[test]
    fn kem_key_restores_from_seed() {
        let key = KemKey::generate();
        assert_eq!(
            KemKey::from_secret(*key.to_secret()).public_key(),
            key.public_key()
        );
    }

    #[test]
    fn symmetric_round_trip_rejects_tampering() {
        let key = SymmetricKey::generate();
        let (nonce, mut ct) = key.seal(b"aad", b"hello");
        assert_eq!(
            key.open("t", &nonce, b"aad", ct.as_slice())
                .unwrap()
                .as_slice(),
            b"hello"
        );
        ct.0[0] ^= 1;
        assert!(key.open("t", &nonce, b"aad", ct.as_slice()).is_err());
    }

    #[test]
    fn ml_dsa_signatures_verify_only_for_the_signed_message() {
        let key = MlDsaKey::generate();
        let signer: &dyn Signer = &key;
        let sig = signer.sign(b"m");
        key.verifying_key().verify("t", b"m", &sig).unwrap();
        assert!(key.verifying_key().verify("t", b"n", &sig).is_err());
        let restored = MlDsaKey::from_seed(&key.to_seed());
        assert_eq!(restored.verifying_key(), key.verifying_key());
    }

    #[test]
    fn ml_dsa_signer_uses_hedged_randomized_signing() {
        let key = MlDsaKey::from_seed(&[0x42; 32]);
        let signer: &dyn Signer = &key;
        let s1 = signer.sign(b"hedged message");
        let s2 = signer.sign(b"hedged message");
        assert_ne!(
            s1, s2,
            "hedged ML-DSA signatures over the same message should use fresh randomness"
        );
        key.verifying_key()
            .verify("t", b"hedged message", &s1)
            .unwrap();
        key.verifying_key()
            .verify("t", b"hedged message", &s2)
            .unwrap();

        let d1 = key.sign_deterministic(b"det message");
        let d2 = key.sign_deterministic(b"det message");
        assert_eq!(d1, d2);
        key.verifying_key()
            .verify("t", b"det message", &d1)
            .unwrap();
    }

    /// Known answer for the whole KEM-DEM: a fixed X-Wing seed and fixed
    /// encapsulation randomness must give these exact bytes, and the
    /// recipient must open them. A change here means existing envelopes may
    /// no longer open; see `tests/kat.rs`.
    #[test]
    fn kem_dem_known_answer() {
        let key = KemKey::from_secret([0x11; 32]);
        let ek = x_wing::EncapsulationKey::try_from(key.public_key().as_slice()).unwrap();
        let (enc, shared) = ek.encapsulate_deterministic(&[0x22; 64].into());
        let sealed = seal_to(
            enc.as_slice(),
            shared.as_slice(),
            b"dern/kat/info",
            b"dern/kat/aad",
            b"dern known-answer plaintext",
        );
        assert_eq!(
            crate::encoding::hex(&crate::encoding::sha256(sealed.enc.as_slice())),
            "b4b222334a17b0e6d4d7ee5af139d472312aa7530a9ce1dac17890ba5fe7f02b"
        );
        assert_eq!(
            crate::encoding::hex(sealed.ct.as_slice()),
            "1f861e03ca36f35edc88f9655f3a8056bacc717ec76aeb8c112eaf75e78bfd4e2887592e6591a9a1d4af11"
        );
        assert_eq!(
            key.open("kat", b"dern/kat/info", b"dern/kat/aad", &sealed)
                .unwrap()
                .as_slice(),
            b"dern known-answer plaintext"
        );
    }
}
