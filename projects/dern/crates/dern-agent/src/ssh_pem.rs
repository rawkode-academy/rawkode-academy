//! Reads the private key formats that end up in `#SshKey` items.
//!
//! Dern writes `openssh-key-v1`, and a 1Password export holds PKCS#8 instead,
//! so both are read here. Only unencrypted keys are accepted, and RSA keys are
//! refused under Dern's `no-rsa` policy.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STD;
use der::asn1::AnyRef;
use der::{Reader as _, SliceReader, Tag, Tagged as _};
use p256::ecdsa::SigningKey as P256SigningKey;
use ssh_key::private::{EcdsaKeypair, EcdsaPrivateKey, Ed25519Keypair, KeypairData};
use ssh_key::{Algorithm, PrivateKey};
use zeroize::Zeroizing;

use crate::error::{AgentError, Result};
use crate::ssh::RSA_DEFERRED_MSG;

const ENCRYPTED: &str =
    "passphrase-encrypted SSH private keys are not supported; store the key without a passphrase";

// DER object identifiers, without tag and length.
const OID_RSA: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x01];
const OID_ED25519: &[u8] = &[0x2b, 0x65, 0x70];
const OID_EC: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01];
const OID_P256: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07];

/// Reads an unencrypted `openssh-key-v1` or PKCS#8 PEM.
pub(crate) fn parse_private_key(pem: &str) -> Result<PrivateKey> {
    if pem.starts_with("-----BEGIN OPENSSH PRIVATE KEY-----") {
        let key = PrivateKey::from_openssh(pem.as_bytes()).map_err(|err| match err {
            ssh_key::Error::Encrypted => AgentError::Unsupported(ENCRYPTED.into()),
            ssh_key::Error::AlgorithmUnsupported {
                algorithm: Algorithm::Rsa { .. },
            } => AgentError::Unsupported(RSA_DEFERRED_MSG.into()),
            ssh_key::Error::AlgorithmUnsupported { algorithm } => {
                AgentError::Unsupported(format!("unsupported OpenSSH key type {algorithm}"))
            }
            other => AgentError::InvalidRequest(format!("invalid OpenSSH private key: {other}")),
        })?;
        if key.is_encrypted() {
            return Err(AgentError::Unsupported(ENCRYPTED.into()));
        }
        return Ok(key);
    }
    let (label, der) = decode_pem(pem)?;
    match label {
        "PRIVATE KEY" => PrivateKey::new(parse_pkcs8(&der)?, "")
            .map_err(|e| AgentError::InvalidRequest(format!("invalid PKCS#8 private key: {e}"))),
        "ENCRYPTED PRIVATE KEY" => Err(AgentError::Unsupported(ENCRYPTED.into())),
        "RSA PRIVATE KEY" => Err(AgentError::Unsupported(RSA_DEFERRED_MSG.into())),
        _ => Err(AgentError::Unsupported(
            "unsupported private key format; store an OpenSSH or PKCS#8 key".into(),
        )),
    }
}

fn malformed(what: &str) -> AgentError {
    AgentError::InvalidRequest(format!("invalid SSH private key: {what}"))
}

/// Splits a PEM document into its label and its decoded contents.
fn decode_pem(pem: &str) -> Result<(&str, Zeroizing<Vec<u8>>)> {
    let (label, rest) = pem
        .strip_prefix("-----BEGIN ")
        .and_then(|rest| rest.split_once("-----"))
        .ok_or_else(|| malformed("not a PEM document"))?;
    let (body, end) = rest
        .split_once("-----END ")
        .ok_or_else(|| malformed("no end marker"))?;
    if end.strip_suffix("-----") != Some(label) {
        return Err(malformed("mismatched end marker"));
    }
    // `Proc-Type: 4,ENCRYPTED` and `DEK-Info` headers.
    if body.contains(':') {
        return Err(AgentError::Unsupported(ENCRYPTED.into()));
    }
    // Neither buffer may grow: that would leave an unwiped copy behind.
    let mut joined = Zeroizing::new(String::with_capacity(body.len()));
    joined.extend(body.chars().filter(|c| !c.is_ascii_whitespace()));
    let mut der = Zeroizing::new(vec![0u8; joined.len()]);
    let len = BASE64_STD
        .decode_slice(joined.as_bytes(), &mut der)
        .map_err(|_| malformed("invalid base64"))?;
    der.truncate(len);
    Ok((label, der))
}

/// The DER values that follow one another in `bytes`.
fn elements(bytes: &[u8]) -> Result<Vec<AnyRef<'_>>> {
    let mut reader = SliceReader::new(bytes).map_err(|_| malformed("invalid DER"))?;
    let mut out = Vec::new();
    while !reader.is_finished() {
        out.push(reader.decode().map_err(|_| malformed("invalid DER"))?);
    }
    Ok(out)
}

/// The members of the one SEQUENCE that `der` holds.
fn sequence(der: &[u8]) -> Result<Vec<AnyRef<'_>>> {
    match elements(der)?.as_slice() {
        [only] if only.tag() == Tag::Sequence => elements(only.value()),
        _ => Err(malformed("expected one DER sequence")),
    }
}

fn octets<'a>(value: &AnyRef<'a>) -> Result<&'a [u8]> {
    if value.tag() == Tag::OctetString {
        Ok(value.value())
    } else {
        Err(malformed("expected an octet string"))
    }
}

/// Reads a PKCS#8 `PrivateKeyInfo`.
///
/// Whatever follows the private key is ignored. 1Password appends the
/// Ed25519 public key with the wrong ASN.1 tagging, which stricter readers
/// refuse; the public key is derived here instead.
fn parse_pkcs8(der: &[u8]) -> Result<KeypairData> {
    let info = sequence(der)?;
    let [version, algorithm, private, ..] = info.as_slice() else {
        return Err(malformed("incomplete PKCS#8 key"));
    };
    if version.tag() != Tag::Integer
        || !matches!(version.value(), [0 | 1])
        || algorithm.tag() != Tag::Sequence
    {
        return Err(malformed("unknown PKCS#8 version"));
    }
    let algorithm = elements(algorithm.value())?;
    let private = octets(private)?;
    let oid = |i: usize| {
        algorithm
            .get(i)
            .filter(|v| v.tag() == Tag::ObjectIdentifier)
            .map(|v| v.value())
    };
    match oid(0) {
        Some(OID_RSA) => Err(AgentError::Unsupported(RSA_DEFERRED_MSG.into())),
        Some(OID_ED25519) => {
            let inner = elements(private)?;
            let [seed] = inner.as_slice() else {
                return Err(malformed("not an Ed25519 key"));
            };
            let seed = octets(seed)?
                .try_into()
                .map_err(|_| malformed("wrong Ed25519 key length"))?;
            Ok(KeypairData::Ed25519(Ed25519Keypair::from_seed(seed)))
        }
        Some(OID_EC) if oid(1) == Some(OID_P256) => {
            let ec = sequence(private)?;
            let [_, scalar, ..] = ec.as_slice() else {
                return Err(malformed("incomplete EC key"));
            };
            let scalar: &[u8; 32] = octets(scalar)?
                .try_into()
                .map_err(|_| malformed("wrong P-256 key length"))?;
            let signing = P256SigningKey::from_slice(scalar)
                .map_err(|_| AgentError::Crypto("invalid NIST P-256 private scalar".into()))?;
            let point = signing.verifying_key().to_sec1_point(false);
            Ok(KeypairData::Ecdsa(EcdsaKeypair::NistP256 {
                public: (*point.as_bytes())
                    .try_into()
                    .map_err(|_| malformed("P-256 public point"))?,
                private: EcdsaPrivateKey::from(*scalar),
            }))
        }
        _ => Err(AgentError::Unsupported(
            "unsupported PKCS#8 key type; use an Ed25519 or P-256 key".into(),
        )),
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;
    use ssh_key::PublicKey;

    use super::*;
    use crate::ssh::{SshKeyAlgorithm, SshPrivateKey};

    fn pem(label: &str, der: &[u8]) -> String {
        let body = BASE64_STD.encode(der);
        let lines: Vec<&str> = body
            .as_bytes()
            .chunks(64)
            .map(|c| std::str::from_utf8(c).unwrap())
            .collect();
        format!(
            "-----BEGIN {label}-----\n{}\n-----END {label}-----\n",
            lines.join("\n")
        )
    }

    /// One DER value with the given tag byte.
    fn tlv(tag: u8, value: &[u8]) -> Vec<u8> {
        let len = value.len();
        let mut out = vec![tag];
        match u8::try_from(len) {
            Ok(short) if short < 0x80 => out.push(short),
            Ok(long) => out.extend_from_slice(&[0x81, long]),
            Err(_) => {
                out.push(0x82);
                out.extend_from_slice(&u16::try_from(len).unwrap().to_be_bytes());
            }
        }
        out.extend_from_slice(value);
        out
    }

    fn pkcs8(algorithm: &[&[u8]], private: &[u8], tail: &[u8]) -> Vec<u8> {
        let algorithm = tlv(0x30, &algorithm.concat());
        tlv(
            0x30,
            &[
                &[2, 1, u8::from(!tail.is_empty())],
                &*algorithm,
                &*tlv(4, private),
                tail,
            ]
            .concat(),
        )
    }

    /// 1Password tags the public key it appends as EXPLICIT, where RFC 8410
    /// asks for IMPLICIT, so standard readers refuse the key.
    #[test]
    fn ed25519_keys_load_as_1password_exports_them() {
        let pair = Ed25519Keypair::from_seed(&[0x42; 32]);
        let expected = PublicKey::from(pair.public).to_bytes().unwrap();
        let bits = [&[0u8][..], pair.public.as_ref()].concat();
        let private = tlv(4, &[0x42; 32]);
        for tail in [
            tlv(0xa1, &tlv(3, &bits)), // As 1Password writes it.
            tlv(0x81, &bits),          // As RFC 8410 has it.
            vec![],
        ] {
            let text = pem(
                "PRIVATE KEY",
                &pkcs8(&[&tlv(6, OID_ED25519)], &private, &tail),
            );
            let key = SshPrivateKey::from_pem(&text).unwrap();
            assert_eq!(key.algorithm(), SshKeyAlgorithm::Ed25519);
            assert_eq!(key.ssh_public_blob(), expected);
            key.sign_wire(b"challenge", 0).unwrap();
        }
    }

    #[test]
    fn p256_keys_load_from_pkcs8() {
        let ec = tlv(0x30, &[&[2, 1, 1][..], &tlv(4, &[0x37; 32])].concat());
        let text = pem(
            "PRIVATE KEY",
            &pkcs8(&[&tlv(6, OID_EC), &tlv(6, OID_P256)], &ec, &[]),
        );
        let key = SshPrivateKey::from_pem(&text).unwrap();
        assert_eq!(key.algorithm(), SshKeyAlgorithm::EcdsaNistP256);
        key.sign_wire(b"challenge", 0).unwrap();
        // P-384, for one, is refused rather than misread.
        let other = pem(
            "PRIVATE KEY",
            &pkcs8(
                &[&tlv(6, OID_EC), &tlv(6, &[0x2b, 0x81, 4, 0, 0x22])],
                &ec,
                &[],
            ),
        );
        assert!(matches!(
            SshPrivateKey::from_pem(&other),
            Err(AgentError::Unsupported(_))
        ));
    }

    #[test]
    fn encrypted_and_rsa_keys_are_refused_with_the_reason() {
        let refused = |text: &str, reason: &str| {
            assert!(matches!(
                SshPrivateKey::from_pem(text),
                Err(AgentError::Unsupported(ref m)) if m.contains(reason)
            ));
        };
        refused(&pem("ENCRYPTED PRIVATE KEY", &[0x30, 0]), "passphrase");
        refused(
            "-----BEGIN RSA PRIVATE KEY-----\nProc-Type: 4,ENCRYPTED\n\nAAAA\n-----END RSA PRIVATE KEY-----",
            "passphrase",
        );
        refused(&pem("RSA PRIVATE KEY", &[0x30, 0]), "no-rsa");
        let rsa = pkcs8(&[&tlv(6, OID_RSA), &[5, 0]], &[0x30, 0], &[]);
        refused(&pem("PRIVATE KEY", &rsa), "no-rsa");
    }

    proptest! {
        /// Item fields are written by any vault member: whatever they hold,
        /// reading a key returns an answer.
        #[test]
        fn untrusted_keys_never_panic(
            label in "PRIVATE KEY|RSA PRIVATE KEY|OPENSSH PRIVATE KEY|",
            der in proptest::collection::vec(any::<u8>(), 0..256),
            text in ".{0,200}",
        ) {
            let _ = SshPrivateKey::from_pem(&pem(&label, &der));
            let _ = SshPrivateKey::from_pem(&text);
        }
    }
}
