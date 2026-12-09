//! One-time codes (TOTP, RFC 6238) for a login's `totp` field, which holds
//! either an `otpauth://totp/...` URI or a bare base32 secret.

use std::time::{SystemTime, UNIX_EPOCH};

use hmac::{Hmac, Mac};
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Algorithm {
    Sha1,
    Sha256,
    Sha512,
}

#[derive(Debug, Clone, PartialEq, Eq, Zeroize, ZeroizeOnDrop)]
struct Params {
    secret: Vec<u8>,
    #[zeroize(skip)]
    algorithm: Algorithm,
    #[zeroize(skip)]
    digits: u32,
    #[zeroize(skip)]
    period: u64,
}

/// HMAC of `message` under `key` with the digest `$d`.
macro_rules! hmac_with {
    ($d:ty, $key:expr, $message:expr) => {{
        let mut m = <Hmac<$d> as Mac>::new_from_slice($key)
            .map_err(|_| DernError::new("the TOTP secret is empty"))?;
        m.update($message);
        Zeroizing::new(m.finalize().into_bytes().to_vec())
    }};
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
    code_at(&parse(&totp)?, now)
}

/// Validates a scanned `otpauth://totp/...` URI or bare base32 secret and
/// returns the trimmed secret string.
#[uniffi::export]
#[allow(clippy::needless_pass_by_value)] // UniFFI passes arguments by value.
pub fn validate_totp_secret(totp: String) -> Result<String> {
    let trimmed = totp.trim();
    let _ = parse(trimmed)?;
    Ok(trimmed.to_owned())
}

fn code_at(p: &Params, now: u64) -> Result<TotpCode> {
    let counter = (now / p.period).to_be_bytes();
    let digest = match p.algorithm {
        Algorithm::Sha1 => hmac_with!(sha1::Sha1, &p.secret, &counter),
        Algorithm::Sha256 => hmac_with!(sha2::Sha256, &p.secret, &counter),
        Algorithm::Sha512 => hmac_with!(sha2::Sha512, &p.secret, &counter),
    };
    let offset = usize::from(digest[digest.len() - 1] & 0x0f);
    let bin = u32::from_be_bytes([
        digest[offset] & 0x7f,
        digest[offset + 1],
        digest[offset + 2],
        digest[offset + 3],
    ]);
    let code = bin % 10u32.pow(p.digits);
    Ok(TotpCode {
        code: format!("{code:0width$}", width = p.digits as usize),
        period: p.period,
        remaining: p.period - now % p.period,
    })
}

fn parse(totp: &str) -> Result<Params> {
    let totp = totp.trim();
    let mut p = Params {
        secret: Vec::new(),
        algorithm: Algorithm::Sha1,
        digits: 6,
        period: 30,
    };
    if !totp
        .get(..10)
        .is_some_and(|s| s.eq_ignore_ascii_case("otpauth://"))
    {
        p.secret = base32(totp)?;
        return Ok(p);
    }
    let url = url::Url::parse(totp).map_err(|e| DernError::new(format!("bad otpauth URI: {e}")))?;
    if !url
        .host_str()
        .is_some_and(|h| h.eq_ignore_ascii_case("totp"))
    {
        return Err(DernError::new("only time-based (totp) codes are supported"));
    }
    let mut secret: Option<Zeroizing<Vec<u8>>> = None;
    for (key, mut value) in url.query_pairs() {
        match key.to_ascii_lowercase().as_str() {
            "secret" => {
                let decoded = Zeroizing::new(base32(&value)?);
                if let std::borrow::Cow::Owned(ref mut owned) = value {
                    owned.zeroize();
                }
                secret = Some(decoded);
            }
            "algorithm" => {
                let norm: String = value
                    .trim()
                    .chars()
                    .filter(|c| *c != '-')
                    .map(|c| c.to_ascii_uppercase())
                    .collect();
                p.algorithm = match norm.as_str() {
                    "SHA1" => Algorithm::Sha1,
                    "SHA256" => Algorithm::Sha256,
                    "SHA512" => Algorithm::Sha512,
                    other => return Err(DernError::new(format!("unknown TOTP algorithm {other}"))),
                }
            }
            "digits" => {
                p.digits = value
                    .parse()
                    .ok()
                    .filter(|d| (6..=8).contains(d))
                    .ok_or_else(|| DernError::new("TOTP digits must be 6, 7 or 8"))?;
            }
            "period" => {
                p.period = value
                    .parse()
                    .ok()
                    .filter(|s| (1..=3600).contains(s))
                    .ok_or_else(|| DernError::new("bad TOTP period"))?;
            }
            _ => {}
        }
    }
    let mut secret_bytes = secret.ok_or_else(|| DernError::new("the otpauth URI has no secret"))?;
    p.secret = std::mem::take(&mut *secret_bytes);
    Ok(p)
}

fn base32(s: &str) -> Result<Vec<u8>> {
    let clean: Zeroizing<String> = Zeroizing::new(
        s.chars()
            .filter(|c| !c.is_whitespace() && *c != '-' && *c != '=')
            .map(|c| c.to_ascii_uppercase())
            .collect(),
    );
    let mut spec = data_encoding::Specification::new();
    spec.symbols.push_str("ABCDEFGHIJKLMNOPQRSTUVWXYZ234567");
    spec.check_trailing_bits = false;
    let encoding = spec.encoding().map_err(|e| DernError::new(e.to_string()))?;
    let bytes = encoding
        .decode(clean.as_bytes())
        .map_err(|_| DernError::new("the TOTP secret is not base32"))?;
    if bytes.is_empty() {
        return Err(DernError::new("the TOTP secret is empty"));
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// RFC 6238 appendix B: the seeds are ASCII digits, as base32.
    const SHA1_SEED: &str = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ";
    const SHA256_SEED: &str = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQGEZA";
    const SHA512_SEED: &str = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQGEZDGNA";

    fn at(uri: &str, t: u64) -> String {
        code_at(&parse(uri).unwrap(), t).unwrap().code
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
        let code = code_at(
            &parse("gezd gnbv gy3t qojq gezd gnbv gy3t qojq").unwrap(),
            59,
        )
        .unwrap();
        assert_eq!(code.code, "287082");
        assert_eq!(code.period, 30);
        assert_eq!(code.remaining, 1);
    }

    #[test]
    fn bad_input_is_refused() {
        assert!(parse("").is_err());
        assert!(parse("not base32!").is_err());
        assert!(parse("otpauth://hotp/x?secret=GEZDGNBV").is_err());
        assert!(parse("otpauth://totp/x").is_err());
        assert!(parse("otpauth://totp/x?secret=GEZDGNBV&digits=12").is_err());
        assert!(parse("otpauth://totp/x?secret=GEZDGNBV&algorithm=MD5").is_err());
        assert!(parse("otpauth://totp/x?secret=GEZDGNBV&period=0").is_err());
    }
}
