//! Reads the private key formats that end up in `#SshKey` items.
//!
//! Dern writes `openssh-key-v1`. A 1Password export holds PKCS#8 instead, and
//! older RSA keys are PKCS#1, so all three are read here. Only unencrypted
//! keys are accepted.
//!
//! RSA is signed with `ring`, which computes in constant time, and only with
//! SHA-2. `ring` does not wipe its own copy of a key when it is dropped, so
//! that copy is made for one signature at a time, never to list a key.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STD;
use crypto_bigint::{BoxedUint, NonZero};
use der::asn1::AnyRef;
use der::{Reader as _, SliceReader, Tag, Tagged as _};
use p256::ecdsa::SigningKey as P256SigningKey;
use ring::rsa::{KeyPairComponents, PublicKeyComponents};
use ring::signature::{RSA_PKCS1_SHA256, RSA_PKCS1_SHA512, RsaKeyPair};
use ssh_key::private::{
    EcdsaKeypair, EcdsaPrivateKey, Ed25519Keypair, KeypairData, RsaKeypair as SshRsaKeypair,
};
use ssh_key::public::{KeyData, RsaPublicKey};
use ssh_key::{Algorithm, HashAlg, Mpint, PrivateKey, PublicKey, Signature};
use zeroize::Zeroizing;

use crate::error::{AgentError, Result};

const ENCRYPTED: &str =
    "passphrase-encrypted SSH private keys are not supported; store the key without a passphrase";

// DER object identifiers, without tag and length.
const OID_RSA: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x01];
const OID_ED25519: &[u8] = &[0x2b, 0x65, 0x70];
const OID_EC: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01];
const OID_P256: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07];

/// Secret key material, wiped on drop.
pub(crate) enum KeyMaterial {
    /// A key `ssh-key` signs with.
    Native(Box<PrivateKey>),
    /// An RSA key, signed with `ring`.
    Rsa(Box<RsaKey>),
}

/// Reads an unencrypted `openssh-key-v1`, PKCS#8 or PKCS#1 PEM.
pub(crate) fn parse_private_key(pem: &str) -> Result<(KeyMaterial, PublicKey)> {
    let native = if pem.starts_with("-----BEGIN OPENSSH PRIVATE KEY-----") {
        let key = PrivateKey::from_openssh(pem.as_bytes()).map_err(|err| match err {
            ssh_key::Error::Encrypted => AgentError::Unsupported(ENCRYPTED.into()),
            ssh_key::Error::AlgorithmUnsupported { algorithm } => {
                AgentError::Unsupported(format!("unsupported OpenSSH key type {algorithm}"))
            }
            other => AgentError::InvalidRequest(format!("invalid OpenSSH private key: {other}")),
        })?;
        if key.is_encrypted() {
            return Err(AgentError::Unsupported(ENCRYPTED.into()));
        }
        if let Some(rsa) = key.key_data().rsa() {
            let public = key.public_key().clone();
            return Ok((
                KeyMaterial::Rsa(Box::new(RsaKey::from_openssh(rsa)?)),
                public,
            ));
        }
        key
    } else {
        let (label, der) = decode_pem(pem)?;
        match label {
            "PRIVATE KEY" => match parse_pkcs8(&der)? {
                Pkcs8Key::Native(data) => PrivateKey::new(data, "").map_err(|e| {
                    AgentError::InvalidRequest(format!("invalid PKCS#8 private key: {e}"))
                })?,
                Pkcs8Key::Rsa(rsa) => return rsa.with_public_key(),
            },
            "RSA PRIVATE KEY" => return RsaKey::from_pkcs1(&der)?.with_public_key(),
            "ENCRYPTED PRIVATE KEY" => return Err(AgentError::Unsupported(ENCRYPTED.into())),
            _ => {
                return Err(AgentError::Unsupported(
                    "unsupported private key format; store an OpenSSH, PKCS#8 or PKCS#1 key".into(),
                ));
            }
        }
    };
    let public = native.public_key().clone();
    Ok((KeyMaterial::Native(Box::new(native)), public))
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

/// The big-endian bytes of a positive INTEGER, without leading zeros.
fn positive<'a>(value: &AnyRef<'a>) -> Result<&'a [u8]> {
    let bytes = value.value();
    if value.tag() != Tag::Integer || bytes.first().is_none_or(|b| b & 0x80 != 0) {
        return Err(malformed("expected a positive integer"));
    }
    Ok(strip_zeros(bytes))
}

fn strip_zeros(bytes: &[u8]) -> &[u8] {
    let zeros = bytes.iter().take_while(|b| **b == 0).count();
    &bytes[zeros..]
}

enum Pkcs8Key {
    Native(KeypairData),
    Rsa(RsaKey),
}

/// Reads a PKCS#8 `PrivateKeyInfo`.
///
/// Whatever follows the private key is ignored. 1Password appends the
/// Ed25519 public key with the wrong ASN.1 tagging, which stricter readers
/// refuse; the public key is derived here instead.
fn parse_pkcs8(der: &[u8]) -> Result<Pkcs8Key> {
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
        Some(OID_RSA) => Ok(Pkcs8Key::Rsa(RsaKey::from_pkcs1(private)?)),
        Some(OID_ED25519) => {
            let inner = elements(private)?;
            let [seed] = inner.as_slice() else {
                return Err(malformed("not an Ed25519 key"));
            };
            let seed = octets(seed)?
                .try_into()
                .map_err(|_| malformed("wrong Ed25519 key length"))?;
            Ok(Pkcs8Key::Native(KeypairData::Ed25519(
                Ed25519Keypair::from_seed(seed),
            )))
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
            Ok(Pkcs8Key::Native(KeypairData::Ecdsa(
                EcdsaKeypair::NistP256 {
                    public: (*point.as_bytes())
                        .try_into()
                        .map_err(|_| malformed("P-256 public point"))?,
                    private: EcdsaPrivateKey::from(*scalar),
                },
            )))
        }
        _ => Err(AgentError::Unsupported(
            "unsupported PKCS#8 key type; use an Ed25519, P-256 or RSA key".into(),
        )),
    }
}

type Secret = Zeroizing<Vec<u8>>;

/// The numbers that make up an RSA key, big-endian without leading zeros.
pub(crate) struct RsaKey {
    n: Vec<u8>,
    e: Vec<u8>,
    d: Secret,
    p: Secret,
    q: Secret,
    dp: Secret,
    dq: Secret,
    qinv: Secret,
}

impl RsaKey {
    /// Reads a PKCS#1 `RSAPrivateKey`.
    #[allow(clippy::many_single_char_names)] // The names RFC 8017 gives them.
    fn from_pkcs1(der: &[u8]) -> Result<Self> {
        let parts = sequence(der)?;
        let [version, n, e, d, p, q, dp, dq, qinv] = parts.as_slice() else {
            return Err(malformed("not a two-prime RSA key"));
        };
        if version.tag() != Tag::Integer || version.value() != [0] {
            return Err(malformed("unknown RSA key version"));
        }
        let secret = |v| Ok::<_, AgentError>(Zeroizing::new(positive(v)?.to_vec()));
        Self {
            n: positive(n)?.to_vec(),
            e: positive(e)?.to_vec(),
            d: secret(d)?,
            p: secret(p)?,
            q: secret(q)?,
            dp: secret(dp)?,
            dq: secret(dq)?,
            qinv: secret(qinv)?,
        }
        .checked()
    }

    /// Converts an `openssh-key-v1` RSA key, which leaves out the two
    /// exponents that PKCS#1 stores.
    fn from_openssh(key: &SshRsaKeypair) -> Result<Self> {
        let secret = |v: &Mpint| Zeroizing::new(v.as_bytes().to_vec());
        let private = key.private();
        let (d, p, q) = (
            secret(private.d()),
            secret(private.p()),
            secret(private.q()),
        );
        Self {
            n: key.public().n().as_bytes().to_vec(),
            e: key.public().e().as_bytes().to_vec(),
            dp: crt_exponent(&d, &p)?,
            dq: crt_exponent(&d, &q)?,
            d,
            p,
            q,
            qinv: secret(private.iqmp()),
        }
        .checked()
    }

    /// Refuses a key that `ring` would not sign with, so that it is reported
    /// when the key is read and never offered to a server.
    fn checked(self) -> Result<Self> {
        let bits = self
            .n
            .first()
            .map_or(0, |top| self.n.len() * 8 - top.leading_zeros() as usize);
        if !matches!(bits, 2048 | 3072 | 4096) {
            return Err(AgentError::Unsupported(format!(
                "RSA SSH keys must have 2048, 3072 or 4096 bits, and this one has {bits}; \
                 use ssh-mldsa44-ed25519 or ssh-ed25519"
            )));
        }
        if self.e.len() < 3 {
            return Err(AgentError::Unsupported(
                "RSA SSH keys must have a public exponent of at least 65537; \
                 use ssh-mldsa44-ed25519 or ssh-ed25519"
                    .into(),
            ));
        }
        Ok(self)
    }

    fn with_public_key(self) -> Result<(KeyMaterial, PublicKey)> {
        let mpint = |bytes: &[u8]| Mpint::from_bytes(bytes).map_err(|_| malformed("RSA number"));
        let public = RsaPublicKey::new(mpint(&self.e)?, mpint(&self.n)?)
            .map_err(|_| malformed("RSA public key"))?;
        Ok((
            KeyMaterial::Rsa(Box::new(self)),
            PublicKey::new(KeyData::Rsa(public), ""),
        ))
    }

    /// Signs `data` as `rsa-sha2-256` or `rsa-sha2-512`.
    pub(crate) fn sign(&self, data: &[u8], hash: HashAlg) -> Result<Signature> {
        let padding = match hash {
            HashAlg::Sha256 => &RSA_PKCS1_SHA256,
            HashAlg::Sha512 => &RSA_PKCS1_SHA512,
            _ => return Err(AgentError::Unsupported("unsupported RSA hash".into())),
        };
        let pair = RsaKeyPair::from_components(&KeyPairComponents {
            public_key: PublicKeyComponents {
                n: self.n.as_slice(),
                e: self.e.as_slice(),
            },
            d: self.d.as_slice(),
            p: self.p.as_slice(),
            q: self.q.as_slice(),
            dP: self.dp.as_slice(),
            dQ: self.dq.as_slice(),
            qInv: self.qinv.as_slice(),
        })
        .map_err(|e| AgentError::Crypto(format!("unusable RSA key: {e}")))?;
        let mut signature = vec![0u8; pair.public().modulus_len()];
        pair.sign(
            padding,
            &ring::rand::SystemRandom::new(),
            data,
            &mut signature,
        )
        .map_err(|_| AgentError::Crypto("RSA signature generation failed".into()))?;
        Signature::new(Algorithm::Rsa { hash: Some(hash) }, signature)
            .map_err(|e| AgentError::Crypto(format!("encoding RSA signature: {e}")))
    }
}

/// `d mod (prime - 1)`, in time that does not depend on the values.
fn crt_exponent(d: &[u8], prime: &[u8]) -> Result<Secret> {
    if prime.is_empty() || d.is_empty() {
        return Err(malformed("RSA number is zero"));
    }
    let number = |bytes| Zeroizing::new(BoxedUint::from_be_slice_vartime(bytes));
    let modulus = Option::<NonZero<BoxedUint>>::from(NonZero::new(
        number(prime).wrapping_sub(BoxedUint::one()),
    ))
    .ok_or_else(|| malformed("RSA prime"))?;
    let modulus = Zeroizing::new(modulus);
    let d = number(d);
    let rest = Zeroizing::new(d.rem(&modulus));
    let bytes = Zeroizing::new(rest.to_be_bytes());
    Ok(Zeroizing::new(strip_zeros(&bytes).to_vec()))
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;
    use ring::signature::{
        RSA_PKCS1_2048_8192_SHA256, RSA_PKCS1_2048_8192_SHA512, RsaPublicKeyComponents,
    };
    use ssh_key::LineEnding;
    use ssh_key::private::RsaPrivateKey;

    use super::*;
    use crate::ssh::{
        SSH_AGENT_RSA_SHA2_256, SSH_AGENT_RSA_SHA2_512, SshKeyAlgorithm, SshPrivateKey,
        SshSigHashAlgorithm, sign_sshsig_with_key,
    };

    // Non-secret RSA-2048 PKCS#1 test vector from ring's own public test suite.
    const RSA_PKCS1_B64: &str = concat!(
        "MIIEpAIBAAKCAQEAzqgEdTJMHcg0eCeBjaWLrAadNBnGFKbqGsajtRDc1yzFFpVJ",
        "Ben++QjUXhMAat8n1Gen2DwRHRpd8V7yk3ca77kgAypbuYn45PXhsFCT0/Ew+YTA",
        "encqNoP03G+yipaBWzISPM3ROVTxnVuLJKED53GjTDKHVcZe1k4ZJP/QTTCyFCzC",
        "YvbgBI/vbbxlLyFHnqHEsdZtKPTUbvcYXjkMv6LgI4BYLzGIu5TrvwXTFIegmv8B",
        "/LtM1L/R8Kgzs4wRgTyENgu1PH1EgQMcQLrYcTu2uDXLCAmO0VujHuS6coqMjhD3",
        "KU4bQWO3ruVyd7/Ygab51D4CxpJao6BD+3+3jQIDJgRFAoIBAAmXY0xHfBoDnUTI",
        "ELKqo8eGKwuI03CCcuHhX2b8k4lwn4oR8+pqWvfv+i0BwYnFDw1by+P6Jy5Wz8Sk",
        "4dOIqdzWXfhiiQJVbItrtqZBcJtaNd0mIsc9RkC/oTWdDnbh8hn44z65vQtZ7BmO",
        "svzKrgNGvYtAHhLjxny2KVacGFouDzWi90FkTBzKXrsTnXeomilT/F4wBIwOYZ8H",
        "yNIdHla4rwcZPQ/fP0nNSfLvMTi1E4hi8UcL0tFuNKK553d6bIyNTLlLTotdYWzV",
        "OTdT57DzHMfaVZuo6Y2IiRTjNHc7r0mK2I2WMetf4y5TpBRb8LpUi/KwpQxj9nsU",
        "45ijSw0CgYEA82ThbvEgF+yVsZIwjAHgh87mGatQpdU3zAGEHckrMLzvDZ8sa71d",
        "wQvfW59sNUpPnyEFIMqnK09cNrjTPxAyTFWVYUGJHkW4S0n1nqW/rG/6OJAKylCZ",
        "r80C9qglfEHOW7LkFTgytcIvkes4n6IDXDz5szdFMcSDyzDOsAclmx0CgYEA2VwJ",
        "lfq9/LzP5j4PMmL4BoaatXHheT6XI0y7m9S2hyp2lTiZVc9s5yRTRaXfgCH32VGV",
        "Y6+8Jmf1MR+tCT3iwCzQaRCbYw1o4792f4p4imrderGZ8tj2pAt8GRDZ2rUqyA0N",
        "MzqsqzIakwnciE3dTbY3oMERWuPAjvpoP5nrczECgYEA1Pfvn5vpR7qdGzvOWeVg",
        "iDmh5GRVPhttET0PY2dYu7RzqJ+ZSYNurUC28xTu46wiRNe283noPzDhd4OtaNUI",
        "aJeInAUcJuFVikoiC/wkKZWGBkS116PvUTrGErnGwKICG7a5zefb0h/lhYdGx5Vj",
        "6bq30GtDqrQ6Clyvq0UZpmECgYA9sjhvF08uo+9La9FgF0nOLWr6i+NfBRF4Yh8W",
        "ojrTbroDwHMTY4kkGWnluH7bD8vPGgvW4a7pe64fLZeqvhmxfb59lJLNtooIl/Vy",
        "NQ6EbGaWYNyXjFBo2lmFJPyooTY1jT5fj2rVz3jZCJyT9HMYkWLOD4xJAqGZArYz",
        "s+aSbQKBgQDdyXEYPc80UMQ+Broq8yN57t6y1nhRP7cGt1oAYJgVQEH0sJ5r44XU",
        "sl2A7CQciZ5KmGoXsKEh2quRoeT8WhgCpwdN8/s/dmHw4cl3meNtId6TfMQglYXb",
        "MKVq8KIo4AEDbteSYl5TaM4QFXSi6XZ/BzOJSfCv3zWM7NGMbW8/VQ=="
    );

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

    fn rsa_pkcs8() -> String {
        let pkcs1 = BASE64_STD.decode(RSA_PKCS1_B64).unwrap();
        pem(
            "PRIVATE KEY",
            &pkcs8(&[&tlv(6, OID_RSA), &[5, 0]], &pkcs1, &[]),
        )
    }

    /// The same RSA key as OpenSSH stores it, without `dP` and `dQ`.
    fn rsa_openssh() -> String {
        let pkcs1 = BASE64_STD.decode(RSA_PKCS1_B64).unwrap();
        let key = RsaKey::from_pkcs1(&pkcs1).unwrap();
        let mpint = |bytes: &[u8]| Mpint::from_bytes(bytes).unwrap();
        let public = RsaPublicKey::new(mpint(&key.e), mpint(&key.n)).unwrap();
        let private = RsaPrivateKey::new(
            mpint(&key.d),
            mpint(&key.qinv),
            mpint(&key.p),
            mpint(&key.q),
        )
        .unwrap();
        let pair = SshRsaKeypair::new(public, private).unwrap();
        PrivateKey::new(KeypairData::Rsa(pair), "old@laptop")
            .unwrap()
            .to_openssh(LineEnding::LF)
            .unwrap()
            .as_str()
            .to_owned()
    }

    #[test]
    fn rsa_keys_sign_with_sha2_from_every_format() {
        let pkcs1 = BASE64_STD.decode(RSA_PKCS1_B64).unwrap();
        let numbers = RsaKey::from_pkcs1(&pkcs1).unwrap();
        let public = RsaPublicKeyComponents {
            n: &numbers.n,
            e: &numbers.e,
        };
        let formats = [pem("RSA PRIVATE KEY", &pkcs1), rsa_pkcs8(), rsa_openssh()];
        let blobs: Vec<Vec<u8>> = formats
            .iter()
            .map(|text| {
                let key = SshPrivateKey::from_pem(text).unwrap();
                assert_eq!(key.algorithm(), SshKeyAlgorithm::Rsa);
                for (flags, name, scheme) in [
                    (
                        SSH_AGENT_RSA_SHA2_256,
                        "rsa-sha2-256",
                        &RSA_PKCS1_2048_8192_SHA256,
                    ),
                    (
                        SSH_AGENT_RSA_SHA2_512,
                        "rsa-sha2-512",
                        &RSA_PKCS1_2048_8192_SHA512,
                    ),
                ] {
                    let wire = key.sign_wire(b"challenge", flags).unwrap();
                    let signature = Signature::try_from(wire.as_slice()).unwrap();
                    assert_eq!(signature.algorithm().as_str(), name);
                    public
                        .verify(scheme, b"challenge", signature.as_bytes())
                        .unwrap();
                }
                // No flag asks for SHA-1.
                assert!(matches!(
                    key.sign_wire(b"challenge", 0),
                    Err(AgentError::Unsupported(ref m)) if m.contains("SHA-1")
                ));
                let armor =
                    sign_sshsig_with_key(&key, "git", SshSigHashAlgorithm::Sha512, b"commit")
                        .unwrap();
                assert!(armor.starts_with("-----BEGIN SSH SIGNATURE-----"));
                key.ssh_public_blob().to_vec()
            })
            .collect();
        assert!(blobs.iter().all(|b| *b == blobs[0]));
        assert_eq!(
            SshPrivateKey::from_pem(&formats[2]).unwrap().comment(),
            "old@laptop"
        );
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
    fn encrypted_weak_and_broken_keys_are_refused() {
        let encrypted = [
            pem("ENCRYPTED PRIVATE KEY", &[0x30, 0]),
            "-----BEGIN RSA PRIVATE KEY-----\nProc-Type: 4,ENCRYPTED\n\nAAAA\n-----END RSA PRIVATE KEY-----"
                .to_owned(),
        ];
        for text in &encrypted {
            assert!(matches!(
                SshPrivateKey::from_pem(text),
                Err(AgentError::Unsupported(ref m)) if m.contains("passphrase")
            ));
        }
        let number = tlv(2, &[0x7f; 128]);
        let small = [&[2, 1, 0][..], &number.repeat(8)].concat();
        assert!(matches!(
            SshPrivateKey::from_pem(&pem("RSA PRIVATE KEY", &tlv(0x30, &small))),
            Err(AgentError::Unsupported(ref m)) if m.contains("1023")
        ));

        // A key whose parts do not belong together never yields a signature.
        let mut key = RsaKey::from_pkcs1(&BASE64_STD.decode(RSA_PKCS1_B64).unwrap()).unwrap();
        key.dp = key.dq.clone();
        assert!(key.sign(b"challenge", HashAlg::Sha512).is_err());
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

        /// Damage anywhere in a real key is refused or signs for itself.
        #[test]
        fn a_damaged_rsa_key_never_panics(at in 0usize..1190, byte in any::<u8>()) {
            let mut der = BASE64_STD.decode(RSA_PKCS1_B64).unwrap();
            let at = at % der.len();
            der[at] = byte;
            if let Ok(key) = SshPrivateKey::from_pem(&pem("RSA PRIVATE KEY", &der)) {
                let _ = key.sign_wire(b"challenge", SSH_AGENT_RSA_SHA2_512);
            }
        }
    }
}
