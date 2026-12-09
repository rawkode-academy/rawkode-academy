//! One-time codes (TOTP, RFC 6238) for a login's `totp` field, which holds
//! either an `otpauth://totp/...` URI or a bare base32 secret.

use std::time::{SystemTime, UNIX_EPOCH};

use zeroize::Zeroizing;

use crate::{DernError, Result};

/// A one-time code and how long it lasts.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TotpCode {
    /// The code, such as `123456`.
    pub code: String,
    /// Seconds each code lasts.
    pub period: u64,
    /// Seconds left for this one.
    pub remaining: u64,
}

/// The code for `totp` (an `otpauth://` URI or a base32 secret) now.
#[uniffi::export]
#[allow(clippy::needless_pass_by_value)] // UniFFI passes arguments by value.
pub fn totp_now(totp: String) -> Result<TotpCode> {
    let totp = Zeroizing::new(totp);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| DernError::new(e.to_string()))?
        .as_secs();
    code_at(&totp, now)
}

/// Validates a scanned `otpauth://totp/...` URI or bare base32 secret and
/// returns the trimmed secret string.
#[uniffi::export]
#[allow(clippy::needless_pass_by_value)] // UniFFI passes arguments by value.
pub fn validate_totp_secret(totp: String) -> Result<String> {
    let totp = Zeroizing::new(totp);
    Ok(dern_core::totp::validate_totp_secret(&totp)?)
}

fn code_at(totp: &str, now: u64) -> Result<TotpCode> {
    let core_code = dern_core::totp::totp_at(totp, now)?;
    Ok(TotpCode {
        code: core_code.code.clone(),
        period: core_code.period,
        remaining: core_code.remaining,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// RFC 6238 appendix B: the seeds are ASCII digits, as base32.
    const SHA1_SEED: &str = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ";
    const SHA256_SEED: &str = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQGEZA";
    const SHA512_SEED: &str = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQGEZDGNA";

    fn at(uri: &str, t: u64) -> String {
        code_at(uri, t).unwrap().code
    }

    #[test]
    fn rfc_6238_vectors() {
        let cases = [
            (59, "94287082", "46119246", "90693936"),
            (1_111_111_109, "07081804", "68084774", "25091201"),
            (1_234_567_890, "89005924", "91819424", "93441116"),
            (20_000_000_000, "65353130", "77737706", "47863826"),
        ];
        for (t, sha1, sha256, sha512) in cases {
            let uri =
                |alg, seed| format!("otpauth://totp/x?secret={seed}&digits=8&algorithm={alg}");
            assert_eq!(at(&uri("SHA1", SHA1_SEED), t), sha1);
            assert_eq!(at(&uri("SHA256", SHA256_SEED), t), sha256);
            assert_eq!(at(&uri("SHA512", SHA512_SEED), t), sha512);
        }
    }

    #[test]
    fn accepts_case_insensitive_uris_and_hyphenated_algorithms() {
        assert_eq!(
            at(
                &format!("OTPAUTH://TOTP/GitHub:alice?SECRET={SHA1_SEED}&DIGITS=8&ALGORITHM=sha-1"),
                59
            ),
            "94287082"
        );
        assert_eq!(
            at(
                &format!("OtpAuth://Totp/x?secret={SHA256_SEED}&digits=8&algorithm=SHA-256"),
                59
            ),
            "46119246"
        );
        assert_eq!(
            at(
                &format!("otpauth://TOTP/x?secret={SHA512_SEED}&digits=8&algorithm=sha-512"),
                59
            ),
            "90693936"
        );
    }

    #[test]
    fn bare_secrets_use_the_defaults() {
        let code = code_at("gezd gnbv gy3t qojq gezd gnbv gy3t qojq", 59).unwrap();
        assert_eq!(code.code, "287082");
        assert_eq!(code.period, 30);
        assert_eq!(code.remaining, 1);
    }

    #[test]
    fn validate_totp_secret_trims_valid_and_rejects_invalid() {
        assert_eq!(
            validate_totp_secret("  JBSWY3DPEHPK3PXP  ".into()).unwrap(),
            "JBSWY3DPEHPK3PXP"
        );
        assert_eq!(
            validate_totp_secret(format!("  otpauth://totp/x?secret={SHA1_SEED}  ")).unwrap(),
            format!("otpauth://totp/x?secret={SHA1_SEED}")
        );
        assert!(validate_totp_secret("otpauth://hotp/x?secret=GEZDGNBV".into()).is_err());
    }

    #[test]
    fn bad_input_is_refused() {
        for bad in [
            "",
            "not base32!",
            "otpauth://hotp/x?secret=GEZDGNBV",
            "otpauth://totp/x",
            "otpauth://totp/x?secret=GEZDGNBV&digits=12",
            "otpauth://totp/x?secret=GEZDGNBV&algorithm=MD5",
            "otpauth://totp/x?secret=GEZDGNBV&period=0",
        ] {
            assert!(code_at(bad, 59).is_err());
            assert!(validate_totp_secret(bad.into()).is_err());
        }
    }
}
