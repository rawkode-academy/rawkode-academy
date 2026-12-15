//! Shamir M-of-N secret sharing for the recovery screen: the split and the
//! combine of `dern_core::shamir`, which also reads the shares the Flutter
//! app split in Dart. Both carry secrets, so both need an unlocked client
//! and drop their result when a lock runs meanwhile (S5).

use dern_core::encoding::hex;
use dern_core::shamir::{ShamirShare, combine_shares, split_secret};
use zeroize::Zeroizing;

use crate::{DernClient, DernError, Result};

/// One share of a split, as the text a trusted contact keeps.
#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct ShamirShareInfo {
    /// One-based position of the share (`1..=total`).
    pub index: u32,
    /// `dern-share:...`: the share itself, a secret. Copy it with sensitive
    /// copy and show it only as a QR code or on demand.
    pub encoded: String,
}

impl std::fmt::Debug for ShamirShareInfo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ShamirShareInfo")
            .field("index", &self.index)
            .field("encoded", &"<redacted>")
            .finish()
    }
}

/// The shares of one split.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ShamirSplitInfo {
    /// Shares needed to recover the secret.
    pub threshold: u32,
    /// Shares issued.
    pub total: u32,
    /// Hex of the salted commitment every share of this split carries, to
    /// tell splits apart.
    pub commitment_hex: String,
    /// The shares, in index order.
    pub shares: Vec<ShamirShareInfo>,
}

/// A secret recovered from shares.
#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct ShamirSecretInfo {
    /// The secret. Show it masked until revealed and copy it sensitively.
    pub secret: String,
    /// Shares the split needed.
    pub threshold: u32,
    /// Shares given, every one of them checked against the others.
    pub shares_used: u32,
}

impl std::fmt::Debug for ShamirSecretInfo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ShamirSecretInfo")
            .field("secret", &"<redacted>")
            .field("threshold", &self.threshold)
            .field("shares_used", &self.shares_used)
            .finish()
    }
}

#[uniffi::export(async_runtime = "tokio")]
impl DernClient {
    /// Splits `secret` (UTF-8 text) into `total` shares, any `threshold` of
    /// which recover it (`2 <= threshold <= total <= 16`).
    #[allow(clippy::needless_pass_by_value)] // UniFFI passes arguments by value.
    pub async fn shamir_split(
        &self,
        secret: String,
        threshold: u32,
        total: u32,
    ) -> Result<ShamirSplitInfo> {
        let secret = Zeroizing::new(secret);
        let started = self.lock_generation.start();
        let result = async {
            self.require_unlocked().await?;
            let (Ok(threshold), Ok(total)) = (u8::try_from(threshold), u8::try_from(total)) else {
                return Err(DernError::new("a split has at most 16 shares"));
            };
            Ok(split_secret(secret.as_bytes(), threshold, total)?)
        }
        .await;
        // The shares are wiped on drop if a lock ran meanwhile.
        let shares = self.release(started, result).await?;
        let commitment_hex = shares
            .first()
            .map_or_else(String::new, |s| hex(s.commitment.as_slice()));
        Ok(ShamirSplitInfo {
            threshold,
            total,
            commitment_hex,
            shares: shares
                .iter()
                .map(|share| ShamirShareInfo {
                    index: u32::from(share.index),
                    encoded: share.encode().as_str().to_owned(),
                })
                .collect(),
        })
    }

    /// Recovers the secret from `shares` (`dern-share:...` texts, from this
    /// app, another Dern client or the Flutter app). Every share is checked:
    /// its digest, that all come from one split, that extra shares lie on
    /// the same polynomial and the salted commitment.
    #[allow(clippy::needless_pass_by_value)] // UniFFI passes arguments by value.
    pub async fn shamir_combine(&self, shares: Vec<String>) -> Result<ShamirSecretInfo> {
        let shares = Zeroizing::new(shares);
        let started = self.lock_generation.start();
        let result = async {
            self.require_unlocked().await?;
            let decoded = shares
                .iter()
                .filter(|s| !s.trim().is_empty())
                .map(|s| ShamirShare::decode(s))
                .collect::<dern_core::Result<Vec<_>>>()?;
            let secret = combine_shares(&decoded)?;
            let text = std::str::from_utf8(&secret)
                .map_err(|_| DernError::new("the recovered secret is not text"))?;
            Ok(Zeroizing::new(ShamirSecretInfo {
                secret: text.to_owned(),
                threshold: decoded.first().map_or(0, |s| u32::from(s.threshold)),
                shares_used: u32::try_from(decoded.len()).unwrap_or(u32::MAX),
            }))
        }
        .await;
        // Wiped, not returned, if a lock ran meanwhile; the copy handed
        // over the FFI is the only one left.
        let info = self.release(started, result).await?;
        Ok(ShamirSecretInfo::clone(&info))
    }
}

impl zeroize::Zeroize for ShamirSecretInfo {
    fn zeroize(&mut self) {
        self.secret.zeroize();
    }
}

impl DernClient {
    /// Fails with the locked error unless the client is unlocked (after the
    /// lazy deadline check).
    async fn require_unlocked(&self) -> Result<()> {
        if self.unlocked_guard().await.is_none() {
            return Err(crate::locked());
        }
        Ok(())
    }
}
