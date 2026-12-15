//! Presence keys: the hardware keys whose signatures prove a user is there.
//!
//! A presence key is a P-256 key that never leaves the platform's secure
//! hardware and signs only after a fresh user check: an Android Keystore
//! key used through a `BiometricPrompt` `CryptoObject`, or a Secure Enclave
//! key with `.userPresence` or `.biometryCurrentSet`. Its public half is
//! sealed in the keyring when it is enrolled, so only someone who knows the
//! unlock secret can enrol or replace it. A cached device key proves
//! nothing about the present: the facade accepts a re-authentication only
//! as a passphrase or a new signature by this key over a challenge it has
//! just issued ([`crate::reauth::Challenge::signed_message`]).
//!
//! Signatures are ECDSA with SHA-256 over the message, as Android's
//! `SHA256withECDSA` and Apple's `ecdsaSignatureMessageX962SHA256` make
//! them, in ASN.1 DER or as the fixed 64-byte `r || s` form.

use std::fmt;

use p256::ecdsa::signature::Verifier as _;
use p256::ecdsa::{Signature, VerifyingKey};
use p256::elliptic_curve::pkcs8::DecodePublicKey as _;

/// The domain-separation prefix of the message a presence key signs to
/// vouch for user verification in a passkey ceremony. A re-authentication
/// message starts with [`crate::reauth::SIGNED_MESSAGE_PREFIX`] instead, so
/// no signature for one is a signature for the other.
pub const USER_VERIFICATION_PREFIX: &[u8] = b"dern-passkey-uv-v1";

/// The message a presence key signs to set the `WebAuthn` user-verified
/// flag on a passkey ceremony: `"dern-passkey-uv-v1" || client_data_hash`.
#[must_use]
pub fn user_verification_message(client_data_hash: &[u8; 32]) -> Vec<u8> {
    let mut message = Vec::with_capacity(USER_VERIFICATION_PREFIX.len() + 32);
    message.extend_from_slice(USER_VERIFICATION_PREFIX);
    message.extend_from_slice(client_data_hash);
    message
}

/// The domain-separation prefix of the message a presence key signs to
/// vouch for user verification when a passkey is created. It differs from
/// [`USER_VERIFICATION_PREFIX`] and from the re-authentication prefix, so a
/// registration proof is neither an assertion nor a re-authentication one.
pub const REGISTRATION_VERIFICATION_PREFIX: &[u8] = b"dern-passkey-uv-create-v1";

/// The message a presence key signs to set the `WebAuthn` user-verified
/// flag on a passkey registration:
/// `"dern-passkey-uv-create-v1" || SHA-256(challenge)`. A registration has
/// no client-data hash before Rust builds `clientDataJSON`, so the proof
/// binds the relying party's challenge instead.
#[must_use]
pub fn registration_verification_message(challenge: &[u8]) -> Vec<u8> {
    use sha2::Digest as _;
    let mut message = Vec::with_capacity(REGISTRATION_VERIFICATION_PREFIX.len() + 32);
    message.extend_from_slice(REGISTRATION_VERIFICATION_PREFIX);
    message.extend_from_slice(&sha2::Sha256::digest(challenge));
    message
}

/// Why a presence key or a signature by it was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresenceError {
    /// The public key is neither a P-256 `SubjectPublicKeyInfo` nor a SEC1
    /// point on the curve.
    MalformedKey,
    /// The signature is neither DER nor 64 bytes.
    MalformedSignature,
    /// The signature does not verify for this key and message.
    BadSignature,
}

impl fmt::Display for PresenceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::MalformedKey => "the presence key is not a P-256 public key",
            Self::MalformedSignature => "the presence signature is malformed",
            Self::BadSignature => "the presence signature does not verify",
        })
    }
}

impl std::error::Error for PresenceError {}

/// An enrolled presence key's public half.
#[derive(Clone, PartialEq, Eq)]
pub struct PresenceKey {
    key: VerifyingKey,
}

impl fmt::Debug for PresenceKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PresenceKey(..)")
    }
}

impl PresenceKey {
    /// Parses a public key as a platform exports it: an X.509
    /// `SubjectPublicKeyInfo` (Android's `PublicKey.getEncoded()`) or a SEC1
    /// point (Apple's `SecKeyCopyExternalRepresentation`, and what the
    /// keyring stores).
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, PresenceError> {
        VerifyingKey::from_public_key_der(bytes)
            .or_else(|_| VerifyingKey::from_sec1_bytes(bytes))
            .map(|key| Self { key })
            .map_err(|_| PresenceError::MalformedKey)
    }

    /// The key as an uncompressed SEC1 point, the form the keyring seals.
    #[must_use]
    pub fn to_sec1_bytes(&self) -> Vec<u8> {
        self.key.to_sec1_point(false).as_bytes().to_vec()
    }

    /// Checks `signature` over `message`.
    pub fn verify(&self, message: &[u8], signature: &[u8]) -> Result<(), PresenceError> {
        let signature = Signature::from_der(signature)
            .or_else(|_| Signature::from_slice(signature))
            .map_err(|_| PresenceError::MalformedSignature)?;
        self.key
            .verify(message, &signature)
            .map_err(|_| PresenceError::BadSignature)
    }
}

#[cfg(test)]
mod tests {
    use p256::ecdsa::SigningKey;
    use p256::ecdsa::signature::Signer as _;
    use p256::elliptic_curve::pkcs8::EncodePublicKey as _;

    use super::*;

    fn signer(seed: u8) -> SigningKey {
        SigningKey::from_slice(&[seed; 32]).unwrap()
    }

    #[test]
    fn a_key_parses_from_spki_and_sec1_and_round_trips() {
        let signing = signer(7);
        let spki = signing
            .verifying_key()
            .to_public_key_der()
            .unwrap()
            .into_vec();
        let from_spki = PresenceKey::from_bytes(&spki).unwrap();
        let sec1 = from_spki.to_sec1_bytes();
        assert_eq!(sec1.len(), 65);
        assert_eq!(PresenceKey::from_bytes(&sec1).unwrap(), from_spki);
        assert_eq!(
            PresenceKey::from_bytes(&[4; 65]),
            Err(PresenceError::MalformedKey)
        );
        assert_eq!(
            PresenceKey::from_bytes(b""),
            Err(PresenceError::MalformedKey)
        );
        assert_eq!(format!("{from_spki:?}"), "PresenceKey(..)");
    }

    #[test]
    fn a_signature_verifies_only_for_its_key_and_message() {
        let signing = signer(7);
        let key = PresenceKey::from_bytes(&signing.verifying_key().to_sec1_bytes()).unwrap();
        let signature: Signature = signing.sign(b"message");
        assert_eq!(
            key.verify(b"message", signature.to_der().as_bytes()),
            Ok(())
        );
        assert_eq!(key.verify(b"message", &signature.to_bytes()), Ok(()));
        assert_eq!(
            key.verify(b"other", signature.to_der().as_bytes()),
            Err(PresenceError::BadSignature)
        );
        let other: Signature = signer(8).sign(b"message");
        assert_eq!(
            key.verify(b"message", other.to_der().as_bytes()),
            Err(PresenceError::BadSignature)
        );
        assert_eq!(
            key.verify(b"message", b"junk"),
            Err(PresenceError::MalformedSignature)
        );
    }

    #[test]
    fn the_user_verification_message_cannot_pass_for_a_reauth_message() {
        let message = user_verification_message(&[3; 32]);
        assert!(message.starts_with(b"dern-passkey-uv-v1"));
        assert_eq!(&message[USER_VERIFICATION_PREFIX.len()..], &[3; 32]);
        assert!(!message.starts_with(crate::reauth::SIGNED_MESSAGE_PREFIX));
    }

    #[test]
    fn the_registration_message_binds_the_challenge_and_no_other_proof() {
        let message = registration_verification_message(b"challenge");
        assert!(message.starts_with(REGISTRATION_VERIFICATION_PREFIX));
        assert_eq!(message.len(), REGISTRATION_VERIFICATION_PREFIX.len() + 32);
        assert_ne!(message, registration_verification_message(b"challenges"));
        assert!(!message.starts_with(USER_VERIFICATION_PREFIX));
        assert!(!message.starts_with(crate::reauth::SIGNED_MESSAGE_PREFIX));
        assert!(!USER_VERIFICATION_PREFIX.starts_with(REGISTRATION_VERIFICATION_PREFIX));
    }
}
