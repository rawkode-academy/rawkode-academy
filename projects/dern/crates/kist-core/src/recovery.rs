//! Recovery kits: a printed 256-bit key that restores the account keys when
//! every device is lost.

use zeroize::Zeroizing;

use crate::crypto::SymmetricKey;
use crate::encoding::{Bytes, hex};
use crate::keys::AccountKeys;
use crate::records::{RecoveryRecord, root_key_hash, types};
use crate::{Error, Result};

/// A recovery kit. Displayed once; never stored by Kist.
#[derive(Clone)]
pub struct RecoveryKit(SymmetricKey);

impl RecoveryKit {
    /// Generates a fresh kit.
    #[must_use]
    pub fn generate() -> Self {
        Self(SymmetricKey::generate())
    }

    /// Human-readable form: `KIST-` followed by 16 groups of 4 hex digits.
    #[must_use]
    pub fn display(&self) -> Zeroizing<String> {
        let h = hex(self.0.expose());
        let groups: Vec<&str> = (0..16).map(|i| &h[i * 4..i * 4 + 4]).collect();
        Zeroizing::new(format!("KIST-{}", groups.join("-")))
    }

    /// Parses the human-readable form, ignoring case, spaces and dashes.
    pub fn parse(s: &str) -> Result<Self> {
        let cleaned: String = s
            .trim()
            .trim_start_matches("KIST")
            .trim_start_matches("kist")
            .chars()
            .filter(char::is_ascii_hexdigit)
            .collect();
        if cleaned.len() != 64 {
            return Err(Error::malformed("recovery kit", "expected 64 hex digits"));
        }
        let mut key = [0u8; 32];
        for (i, byte) in key.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&cleaned[i * 2..i * 2 + 2], 16)
                .map_err(|e| Error::malformed("recovery kit", e))?;
        }
        Ok(Self(SymmetricKey::from_bytes(key)))
    }

    fn aad(root_hash: &Bytes) -> Vec<u8> {
        let mut t = crate::encoding::Transcript::new("kist/v1/recovery");
        t.append("rootKeyHash", root_hash.as_slice());
        t.as_bytes().to_vec()
    }

    /// Encrypts the account keys into a backup record.
    #[must_use]
    pub fn seal(&self, account: &AccountKeys) -> RecoveryRecord {
        let hash = root_key_hash(account.root().verifying_key().as_slice());
        let key = self.0.derive(b"kist/v1/recovery-key");
        let (nonce, ct) = key.seal(&Self::aad(&hash), &account.export());
        RecoveryRecord {
            ty: types::RECOVERY.into(),
            root_key_hash: hash,
            nonce,
            ct,
        }
    }

    /// Decrypts the account keys from a backup record.
    pub fn open(&self, rec: &RecoveryRecord) -> Result<AccountKeys> {
        let key = self.0.derive(b"kist/v1/recovery-key");
        let raw = Zeroizing::new(key.open(
            "recovery backup",
            &rec.nonce,
            &Self::aad(&rec.root_key_hash),
            rec.ct.as_slice(),
        )?);
        let account = AccountKeys::import(&raw)?;
        if root_key_hash(account.root().verifying_key().as_slice()) != rec.root_key_hash {
            return Err(Error::Protocol(
                "recovery backup is for a different root key".into(),
            ));
        }
        Ok(account)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kit_round_trips_through_display_and_opens_backup() {
        let account = AccountKeys::generate();
        let kit = RecoveryKit::generate();
        let rec = kit.seal(&account);
        let parsed = RecoveryKit::parse(&kit.display().to_lowercase()).unwrap();
        let restored = parsed.open(&rec).unwrap();
        assert_eq!(
            restored.root().verifying_key(),
            account.root().verifying_key()
        );
        assert!(RecoveryKit::generate().open(&rec).is_err());
    }
}
