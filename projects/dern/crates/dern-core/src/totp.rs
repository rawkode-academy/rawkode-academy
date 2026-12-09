//! Time-based One-Time Password (TOTP, RFC 6238) parsing and code generation.
//!
//! Accepts either an `otpauth://totp/...` URI or a bare Base32 secret, backed
//! by `totp-rs` with `Zeroizing` secret handling.

use std::borrow::Cow;
use std::fmt;

use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use crate::{Error, Result};

/// Minimum supported TOTP code digit count.
pub const MIN_TOTP_DIGITS: u8 = 6;
/// Maximum supported TOTP code digit count.
pub const MAX_TOTP_DIGITS: u8 = 8;
/// Minimum supported TOTP step period in seconds.
pub const MIN_TOTP_PERIOD_SECS: u64 = 1;
/// Maximum supported TOTP step period in seconds.
pub const MAX_TOTP_PERIOD_SECS: u64 = 3600;
/// Default TOTP digit count.
pub const DEFAULT_TOTP_DIGITS: u8 = 6;
/// Default TOTP step period in seconds.
pub const DEFAULT_TOTP_PERIOD_SECS: u64 = 30;

/// Hash algorithm used for HMAC-based TOTP generation (RFC 6238).
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, Default, serde::Serialize, serde::Deserialize,
)]
pub enum TotpAlgorithm {
    /// HMAC-SHA-1 (RFC 6238 default).
    #[default]
    Sha1,
    /// HMAC-SHA-256.
    Sha256,
    /// HMAC-SHA-512.
    Sha512,
}

impl TotpAlgorithm {
    /// Canonical uppercase algorithm label (`"SHA1"`, `"SHA256"`, `"SHA512"`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Sha1 => "SHA1",
            Self::Sha256 => "SHA256",
            Self::Sha512 => "SHA512",
        }
    }

    const fn to_totp_rs(self) -> totp_rs::Algorithm {
        match self {
            Self::Sha1 => totp_rs::Algorithm::SHA1,
            Self::Sha256 => totp_rs::Algorithm::SHA256,
            Self::Sha512 => totp_rs::Algorithm::SHA512,
        }
    }
}

impl fmt::Display for TotpAlgorithm {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A generated TOTP code and its validity window metadata.
///
/// The secret `code` is zeroised on drop and redacted from `Debug` output.
#[derive(Clone, PartialEq, Eq, Zeroize, ZeroizeOnDrop, serde::Serialize, serde::Deserialize)]
pub struct TotpCode {
    /// The decimal OTP code, such as `"123456"`.
    pub code: String,
    /// Time-step period in seconds (`1..=3600`).
    pub period: u64,
    /// Seconds remaining before the current step expires (`1..=period`).
    pub remaining: u64,
}

impl fmt::Debug for TotpCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TotpCode")
            .field("code", &"[REDACTED]")
            .field("period", &self.period)
            .field("remaining", &self.remaining)
            .finish()
    }
}

struct ParsedTotp {
    algorithm: TotpAlgorithm,
    digits: u8,
    period: u64,
    secret: totp_rs::Secret,
}

fn decode_base32_secret(raw: &str) -> Result<totp_rs::Secret> {
    let cleaned: Zeroizing<String> = Zeroizing::new(
        raw.chars()
            .filter(|c| !c.is_whitespace() && *c != '-')
            .map(|c| c.to_ascii_uppercase())
            .collect(),
    );
    let stripped = cleaned.trim_end_matches('=');
    if stripped.is_empty() {
        return Err(Error::malformed("totp secret", "the TOTP secret is empty"));
    }
    if stripped.contains('=') {
        return Err(Error::malformed(
            "totp secret",
            "the TOTP secret has invalid Base32 padding",
        ));
    }
    let secret = totp_rs::Secret::try_from_base32(stripped)
        .map_err(|_| Error::malformed("totp secret", "the TOTP secret is not valid Base32"))?;
    if secret.as_bytes().is_empty() {
        return Err(Error::malformed("totp secret", "the TOTP secret is empty"));
    }
    Ok(secret)
}

fn parse_algorithm(raw: &str) -> Result<TotpAlgorithm> {
    let norm: String = raw
        .trim()
        .chars()
        .filter(|c| *c != '-')
        .map(|c| c.to_ascii_uppercase())
        .collect();
    match norm.as_str() {
        "SHA1" => Ok(TotpAlgorithm::Sha1),
        "SHA256" => Ok(TotpAlgorithm::Sha256),
        "SHA512" => Ok(TotpAlgorithm::Sha512),
        other => Err(Error::malformed(
            "totp algorithm",
            format!("unsupported TOTP algorithm {other:?}"),
        )),
    }
}

fn parse_totp_spec(spec: &str) -> Result<ParsedTotp> {
    let trimmed = spec.trim();
    if trimmed.is_empty() {
        return Err(Error::malformed("totp secret", "the TOTP secret is empty"));
    }

    if !trimmed
        .get(..8)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("otpauth:"))
    {
        return Ok(ParsedTotp {
            algorithm: TotpAlgorithm::Sha1,
            digits: DEFAULT_TOTP_DIGITS,
            period: DEFAULT_TOTP_PERIOD_SECS,
            secret: decode_base32_secret(trimmed)?,
        });
    }

    let url = url::Url::parse(trimmed).map_err(|e| Error::malformed("otpauth URI", e))?;
    if !url.scheme().eq_ignore_ascii_case("otpauth") {
        return Err(Error::malformed(
            "otpauth URI",
            "URI scheme must be otpauth",
        ));
    }
    if !url
        .host_str()
        .is_some_and(|h| h.eq_ignore_ascii_case("totp"))
    {
        return Err(Error::malformed(
            "otpauth URI",
            "only time-based (totp) URIs are supported",
        ));
    }

    let mut algorithm = TotpAlgorithm::Sha1;
    let mut digits = DEFAULT_TOTP_DIGITS;
    let mut period = DEFAULT_TOTP_PERIOD_SECS;
    let mut secret: Option<totp_rs::Secret> = None;

    for (key, mut value) in url.query_pairs() {
        match key.to_ascii_lowercase().as_str() {
            "secret" => {
                let res = decode_base32_secret(&value);
                if let Cow::Owned(ref mut owned) = value {
                    owned.zeroize();
                }
                secret = Some(res?);
            }
            "algorithm" => {
                algorithm = parse_algorithm(&value)?;
            }
            "digits" => {
                digits = value
                    .trim()
                    .parse::<u8>()
                    .ok()
                    .filter(|d| (MIN_TOTP_DIGITS..=MAX_TOTP_DIGITS).contains(d))
                    .ok_or_else(|| {
                        Error::malformed("totp digits", "TOTP digits must be 6, 7 or 8")
                    })?;
            }
            "period" => {
                period = value
                    .trim()
                    .parse::<u64>()
                    .ok()
                    .filter(|p| (MIN_TOTP_PERIOD_SECS..=MAX_TOTP_PERIOD_SECS).contains(p))
                    .ok_or_else(|| {
                        Error::malformed("totp period", "TOTP period must be 1..=3600 seconds")
                    })?;
            }
            _ => {}
        }
    }

    let secret = secret.ok_or_else(|| {
        Error::malformed("otpauth URI", "the otpauth URI has no secret parameter")
    })?;

    Ok(ParsedTotp {
        algorithm,
        digits,
        period,
        secret,
    })
}

/// Computes an RFC 6238 TOTP code for `spec` at Unix timestamp `now_secs`.
///
/// `spec` may be an `otpauth://totp/...` URI or a bare Base32 secret (ignoring
/// whitespace, hyphens, and ASCII case).
pub fn totp_at(spec: &str, now_secs: u64) -> Result<TotpCode> {
    let parsed = parse_totp_spec(spec)?;
    let period = parsed.period;
    let totp = totp_rs::Builder::new()
        .with_algorithm(parsed.algorithm.to_totp_rs())
        .with_digits(parsed.digits)
        .with_step_duration(period)
        .with_skew(0)
        .with_secret(parsed.secret)
        .build_noncompliant();
    let token = totp.generate(now_secs);
    let code = token.to_string();
    let remaining = period - (now_secs % period);
    Ok(TotpCode {
        code,
        period,
        remaining,
    })
}

/// Validates an `otpauth://totp/...` URI or bare Base32 secret and returns
/// the trimmed specification string.
pub fn validate_totp_secret(spec: &str) -> Result<String> {
    let trimmed = spec.trim();
    let _ = parse_totp_spec(trimmed)?;
    Ok(trimmed.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// RFC 6238 Appendix B test seeds (`"12345678901234567890"` and extended
    /// variants for SHA-256 and SHA-512), Base32-encoded.
    const SHA1_SEED: &str = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ";
    const SHA256_SEED: &str = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQGEZA";
    const SHA512_SEED: &str = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQGEZDGNA";

    #[test]
    fn rfc_6238_appendix_b_vectors() {
        let cases = [
            (59, "94287082", "46119246", "90693936"),
            (1_111_111_109, "07081804", "68084774", "25091201"),
            (1_111_111_111, "14050471", "67062674", "99943326"),
            (1_234_567_890, "89005924", "91819424", "93441116"),
            (2_000_000_000, "69279037", "90698825", "38618901"),
            (20_000_000_000, "65353130", "77737706", "47863826"),
        ];

        for (ts, sha1, sha256, sha512) in cases {
            let uri =
                |alg, seed| format!("otpauth://totp/x?secret={seed}&digits=8&algorithm={alg}");
            assert_eq!(totp_at(&uri("SHA1", SHA1_SEED), ts).unwrap().code, sha1);
            assert_eq!(
                totp_at(&uri("SHA256", SHA256_SEED), ts).unwrap().code,
                sha256
            );
            assert_eq!(
                totp_at(&uri("SHA512", SHA512_SEED), ts).unwrap().code,
                sha512
            );
        }
    }

    #[test]
    fn real_world_80_bit_secret_and_defaults() {
        // 80-bit (10-byte) secret commonly provisioned by real-world services
        // (`JBSWY3DPEHPK3PXP` = b"Hello!\xde\xad\xbe\xef").
        let code_at_59 = totp_at("JBSWY3DPEHPK3PXP", 59).unwrap();
        assert_eq!(code_at_59.code, "996554");
        assert_eq!(code_at_59.period, 30);
        assert_eq!(code_at_59.remaining, 1);

        let code_at_60 = totp_at("JBSWY3DPEHPK3PXP", 60).unwrap();
        assert_eq!(code_at_60.code, "602287");
        assert_eq!(code_at_60.period, 30);
        assert_eq!(code_at_60.remaining, 30);
    }

    #[test]
    fn whitespace_hyphen_case_and_padding_insensitive_base32() {
        let bare = totp_at("gezd gnbv-gy3t qojq\tgezd-gnbv\ngy3t qojq====", 59).unwrap();
        assert_eq!(bare.code, "287082");
        assert_eq!(bare.period, 30);
        assert_eq!(bare.remaining, 1);

        let uri_1 = totp_at(
            &format!("OTPAUTH://TOTP/GitHub:alice?SECRET={SHA1_SEED}&DIGITS=8&ALGORITHM=sha-1"),
            59,
        )
        .unwrap();
        assert_eq!(uri_1.code, "94287082");

        let uri_256 = totp_at(
            &format!("OtpAuth://Totp/x?secret={SHA256_SEED}&digits=8&algorithm=SHA-256"),
            59,
        )
        .unwrap();
        assert_eq!(uri_256.code, "46119246");

        let uri_512 = totp_at(
            &format!("otpauth://TOTP/x?secret={SHA512_SEED}&digits=8&algorithm=sha-512"),
            59,
        )
        .unwrap();
        assert_eq!(uri_512.code, "90693936");
    }

    #[test]
    fn seven_digits_and_custom_period_work_and_debug_redacts_code() {
        let res = totp_at(
            &format!("otpauth://totp/Acme:alice?secret={SHA1_SEED}&digits=7&period=60"),
            75,
        )
        .unwrap();
        assert_eq!(res.code.len(), 7);
        assert_eq!(res.period, 60);
        assert_eq!(res.remaining, 45);
        assert!(!format!("{res:?}").contains(&res.code));

        let min_p = totp_at("JBSWY3DPEHPK3PXP", 0).unwrap();
        assert_eq!(min_p.remaining, 30);

        let one_sec = totp_at("otpauth://totp/x?secret=JBSWY3DPEHPK3PXP&period=1", 42).unwrap();
        assert_eq!(one_sec.period, 1);
        assert_eq!(one_sec.remaining, 1);

        let hour_p = totp_at("otpauth://totp/x?secret=JBSWY3DPEHPK3PXP&period=3600", 3599).unwrap();
        assert_eq!(hour_p.period, 3600);
        assert_eq!(hour_p.remaining, 1);
    }

    #[test]
    fn validate_totp_secret_trims_and_preserves_valid_specs() {
        let uri = "  otpauth://totp/GitHub:alice?secret=JBSWY3DPEHPK3PXP&digits=6  ";
        assert_eq!(
            validate_totp_secret(uri).unwrap(),
            "otpauth://totp/GitHub:alice?secret=JBSWY3DPEHPK3PXP&digits=6"
        );
        assert_eq!(
            validate_totp_secret("  jbsw-y3dp ehpk 3pxp  ").unwrap(),
            "jbsw-y3dp ehpk 3pxp"
        );
        assert!(validate_totp_secret("otpauth://hotp/x?secret=JBSWY3DPEHPK3PXP").is_err());
    }

    #[test]
    fn invalid_inputs_are_rejected() {
        for bad in [
            "",
            "   ",
            "---",
            "====",
            "A",
            "not base32!",
            "JBSW=Y3DP",
            "https://example.com/totp?secret=JBSWY3DPEHPK3PXP",
            "otpauth:totp?secret=JBSWY3DPEHPK3PXP",
            "otpauth://hotp/x?secret=GEZDGNBV",
            "otpauth://steam/x?secret=GEZDGNBV",
            "otpauth://totp/x",
            "otpauth://totp/x?secret=",
            "otpauth://totp/x?secret=A",
            "otpauth://totp/x?secret=not-base32!",
            "otpauth://totp/x?secret=GEZDGNBV&digits=5",
            "otpauth://totp/x?secret=GEZDGNBV&digits=9",
            "otpauth://totp/x?secret=GEZDGNBV&digits=12",
            "otpauth://totp/x?secret=GEZDGNBV&digits=abc",
            "otpauth://totp/x?secret=GEZDGNBV&algorithm=MD5",
            "otpauth://totp/x?secret=GEZDGNBV&algorithm=STEAM",
            "otpauth://totp/x?secret=GEZDGNBV&algorithm=",
            "otpauth://totp/x?secret=GEZDGNBV&period=0",
            "otpauth://totp/x?secret=GEZDGNBV&period=3601",
            "otpauth://totp/x?secret=GEZDGNBV&period=-30",
            "otpauth://totp/x?secret=GEZDGNBV&period=abc",
        ] {
            assert!(
                totp_at(bad, 59).is_err(),
                "expected totp_at({bad:?}) to fail"
            );
            assert!(
                validate_totp_secret(bad).is_err(),
                "expected validate_totp_secret({bad:?}) to fail"
            );
        }
    }
}
