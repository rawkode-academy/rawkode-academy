//! Recovery kits: a printed 256-bit secret from which the account keys are
//! derived.
//!
//! The account root key (which certifies and revokes devices) and the account
//! key (which receives a copy of every vault key) exist only while a kit is
//! entered. No device stores them, so revoking a device actually cuts it off:
//! it cannot certify new devices, revoke others, or open future epochs.

use hkdf::Hkdf;
use sha2::Sha256;
use zeroize::Zeroizing;

use crate::crypto::SymmetricKey;
use crate::encoding::hex;
use crate::keys::AccountKeys;
use crate::{Error, Result};

/// A recovery kit. Displayed once; never stored by Dern.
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
}
