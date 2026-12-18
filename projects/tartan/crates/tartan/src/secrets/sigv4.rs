//! AWS Signature Version 4 request signing, in process.
//!
//! Only what the Secrets Manager backend needs: a request with a path of `/`, no query string and
//! a body, signed with temporary credentials from STS.

use std::fmt;

use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};

type HmacSha256 = Hmac<Sha256>;

/// AWS credentials used to sign a request. The secret and session token are redacted in `Debug`.
#[derive(Clone, PartialEq, Eq)]
pub struct AwsCredentials {
    /// The access key id.
    pub access_key_id: String,
    /// The secret access key.
    pub secret_access_key: String,
    /// The session token of temporary credentials, sent as `x-amz-security-token`.
    pub session_token: Option<String>,
}

impl fmt::Debug for AwsCredentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AwsCredentials")
            .field("access_key_id", &self.access_key_id)
            .field("secret_access_key", &"[REDACTED]")
            .field(
                "session_token",
                &self.session_token.as_ref().map(|_| "[REDACTED]"),
            )
            .finish()
    }
}

/// Where and when a request is signed.
#[derive(Clone, Copy, Debug)]
pub struct SigningScope<'a> {
    /// The region, such as `eu-west-2`.
    pub region: &'a str,
    /// The service's signing name, such as `secretsmanager`.
    pub service: &'a str,
    /// The request time as `YYYYMMDD'T'HHMMSS'Z'`.
    pub amz_date: &'a str,
}

/// A request to sign: its method, its headers other than `x-amz-date` and
/// `x-amz-security-token` (which [`sign`] adds) and its body. Header names must be lowercase.
#[derive(Clone, Copy, Debug)]
pub struct UnsignedRequest<'a> {
    /// The HTTP method.
    pub method: &'a str,
    /// The headers to sign, `host` among them.
    pub headers: &'a [(&'a str, &'a str)],
    /// The body.
    pub body: &'a [u8],
}

/// Signs `request` and returns the headers to add to it: `x-amz-date`, `x-amz-security-token`
/// when the credentials have a session token, and `authorization`.
pub fn sign(
    credentials: &AwsCredentials,
    scope: SigningScope<'_>,
    request: UnsignedRequest<'_>,
) -> Vec<(&'static str, String)> {
    let mut headers: Vec<(String, String)> = request
        .headers
        .iter()
        .map(|(name, value)| (name.to_ascii_lowercase(), value.trim().to_owned()))
        .collect();
    headers.push(("x-amz-date".to_owned(), scope.amz_date.to_owned()));
    if let Some(token) = &credentials.session_token {
        headers.push(("x-amz-security-token".to_owned(), token.clone()));
    }
    headers.sort();

    let canonical_headers: String = headers
        .iter()
        .map(|(name, value)| format!("{name}:{value}\n"))
        .collect();
    let signed_headers = headers
        .iter()
        .map(|(name, _)| name.as_str())
        .collect::<Vec<_>>()
        .join(";");
    let canonical_request = format!(
        "{}\n/\n\n{canonical_headers}\n{signed_headers}\n{}",
        request.method,
        hex::encode(Sha256::digest(request.body))
    );

    let date = &scope.amz_date[..8];
    let credential_scope = format!("{date}/{}/{}/aws4_request", scope.region, scope.service);
    let string_to_sign = format!(
        "AWS4-HMAC-SHA256\n{}\n{credential_scope}\n{}",
        scope.amz_date,
        hex::encode(Sha256::digest(canonical_request.as_bytes()))
    );

    let key = [date, scope.region, scope.service, "aws4_request"]
        .iter()
        .fold(
            format!("AWS4{}", credentials.secret_access_key).into_bytes(),
            |key, part| hmac(&key, part.as_bytes()),
        );
    let signature = hex::encode(hmac(&key, string_to_sign.as_bytes()));

    let mut out = vec![("x-amz-date", scope.amz_date.to_owned())];
    if let Some(token) = &credentials.session_token {
        out.push(("x-amz-security-token", token.clone()));
    }
    out.push((
        "authorization",
        format!(
            "AWS4-HMAC-SHA256 Credential={}/{credential_scope}, SignedHeaders={signed_headers}, \
             Signature={signature}",
            credentials.access_key_id
        ),
    ));
    out
}

fn hmac(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut mac = HmacSha256::new_from_slice(key).expect("HMAC accepts keys of any length");
    mac.update(data);
    mac.finalize().into_bytes().to_vec()
}

/// Formats milliseconds since the Unix epoch as SigV4's `YYYYMMDD'T'HHMMSS'Z'`.
pub fn amz_date(now_ms: i64) -> String {
    let secs = now_ms.div_euclid(1000);
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}{month:02}{day:02}T{:02}{:02}{:02}Z",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

/// Converts days since 1970-01-01 to a proleptic Gregorian date (Howard Hinnant's algorithm).
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn example_credentials() -> AwsCredentials {
        AwsCredentials {
            access_key_id: "AKIDEXAMPLE".to_owned(),
            secret_access_key: "wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY".to_owned(),
            session_token: None,
        }
    }

    fn signature_of(headers: &[(&'static str, String)]) -> String {
        let auth = &headers
            .iter()
            .find(|(n, _)| *n == "authorization")
            .expect("test step")
            .1;
        auth.rsplit("Signature=")
            .next()
            .expect("test step")
            .to_owned()
    }

    // The `get-vanilla` and `post-vanilla` cases of AWS's SigV4 test suite.
    #[test]
    fn matches_aws_test_suite() {
        let scope = SigningScope {
            region: "us-east-1",
            service: "service",
            amz_date: "20150830T123600Z",
        };
        let headers = [("host", "example.amazonaws.com")];
        for (method, expected) in [
            (
                "GET",
                "5fa00fa31553b73ebf1942676e86291e8372ff2a2260956d9b8aae1d763fbf31",
            ),
            (
                "POST",
                "5da7c1a2acd57cee7505fc6676e4e544621c30862966e37dddb68e92efbe5d6b",
            ),
        ] {
            let signed = sign(
                &example_credentials(),
                scope,
                UnsignedRequest {
                    method,
                    headers: &headers,
                    body: b"",
                },
            );
            assert_eq!(signature_of(&signed), expected, "{method}");
        }
    }

    #[test]
    fn session_token_is_signed_and_sent() {
        let mut credentials = example_credentials();
        credentials.session_token = Some("token".to_owned());
        let signed = sign(
            &credentials,
            SigningScope {
                region: "us-east-1",
                service: "service",
                amz_date: "20150830T123600Z",
            },
            UnsignedRequest {
                method: "GET",
                headers: &[("host", "example.amazonaws.com")],
                body: b"",
            },
        );
        assert!(signed.contains(&("x-amz-security-token", "token".to_owned())));
        let auth = &signed
            .iter()
            .find(|(n, _)| *n == "authorization")
            .expect("test step")
            .1;
        assert!(auth.contains("SignedHeaders=host;x-amz-date;x-amz-security-token,"));
        assert!(!format!("{credentials:?}").contains("wJalr"));
    }

    #[test]
    fn formats_amz_dates() {
        assert_eq!(amz_date(1_440_938_160_000), "20150830T123600Z");
        assert_eq!(amz_date(0), "19700101T000000Z");
        assert_eq!(amz_date(1_709_164_800_000), "20240229T000000Z");
    }
}
