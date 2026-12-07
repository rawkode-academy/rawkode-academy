//! Wire encodings: base64url byte strings for JSON records, and transcripts
//! for everything that gets signed or bound into AEAD associated data.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use sha2::{Digest as _, Sha256};

use crate::{Error, Result};

/// Encodes bytes as unpadded base64url.
#[must_use]
pub fn b64(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

/// Decodes unpadded base64url.
pub fn unb64(s: &str) -> Result<Vec<u8>> {
    URL_SAFE_NO_PAD
        .decode(s.trim_end_matches('='))
        .map_err(|e| Error::malformed("base64url", e))
}

/// Lowercase hex encoding.
#[must_use]
pub fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut s, b| {
            let _ = write!(s, "{b:02x}");
            s
        })
}

/// SHA-256 of `data`.
#[must_use]
pub fn sha256(data: &[u8]) -> [u8; 32] {
    Sha256::digest(data).into()
}

/// A byte string that serializes as unpadded base64url.
#[derive(Clone, PartialEq, Eq, Hash, Default)]
pub struct Bytes(pub Vec<u8>);

impl Bytes {
    /// Returns the bytes as a slice.
    #[must_use]
    pub fn as_slice(&self) -> &[u8] {
        &self.0
    }

    /// Converts to a fixed-size array, failing if the length differs.
    pub fn to_array<const N: usize>(&self, what: &'static str) -> Result<[u8; N]> {
        self.0.as_slice().try_into().map_err(|_| {
            Error::malformed(what, format!("expected {N} bytes, got {}", self.0.len()))
        })
    }
}

impl std::fmt::Debug for Bytes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Bytes({})", b64(&self.0))
    }
}

impl From<Vec<u8>> for Bytes {
    fn from(v: Vec<u8>) -> Self {
        Self(v)
    }
}

impl From<&[u8]> for Bytes {
    fn from(v: &[u8]) -> Self {
        Self(v.to_vec())
    }
}

impl<const N: usize> From<[u8; N]> for Bytes {
    fn from(v: [u8; N]) -> Self {
        Self(v.to_vec())
    }
}

impl Serialize for Bytes {
    fn serialize<S: Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        s.serialize_str(&b64(&self.0))
    }
}

impl<'de> Deserialize<'de> for Bytes {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        unb64(&s).map(Self).map_err(serde::de::Error::custom)
    }
}

/// A domain-separated, length-prefixed byte transcript.
///
/// Signatures and AEAD associated data are always computed over a transcript,
/// never over JSON, so that re-serialization by a PDS cannot change what was
/// signed and fields cannot be confused with one another.
#[derive(Debug, Clone)]
pub struct Transcript(Vec<u8>);

impl Transcript {
    /// Starts a transcript for `domain`, e.g. `"dern/v1/item"`.
    #[must_use]
    pub fn new(domain: &str) -> Self {
        let mut t = Self(Vec::with_capacity(256));
        t.append("domain", domain.as_bytes());
        t
    }

    /// Appends a labelled field.
    pub fn append(&mut self, label: &str, value: &[u8]) -> &mut Self {
        for part in [label.as_bytes(), value] {
            let len = u32::try_from(part.len()).expect("transcript field over 4 GiB");
            self.0.extend_from_slice(&len.to_be_bytes());
            self.0.extend_from_slice(part);
        }
        self
    }

    /// Appends a labelled string field.
    pub fn append_str(&mut self, label: &str, value: &str) -> &mut Self {
        self.append(label, value.as_bytes())
    }

    /// Appends a labelled integer field.
    pub fn append_u64(&mut self, label: &str, value: u64) -> &mut Self {
        self.append(label, &value.to_be_bytes())
    }

    /// Appends an optional field, distinguishing absent from empty.
    pub fn append_opt(&mut self, label: &str, value: Option<&[u8]>) -> &mut Self {
        match value {
            Some(v) => self.append_u64(label, 1).append(label, v),
            None => self.append_u64(label, 0),
        }
    }

    /// Returns the transcript bytes.
    #[must_use]
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    /// Returns the SHA-256 digest of the transcript.
    #[must_use]
    pub fn digest(&self) -> [u8; 32] {
        sha256(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bytes_round_trip_as_base64url() {
        let b = Bytes(vec![0, 255, 16]);
        let json = serde_json::to_string(&b).unwrap();
        assert_eq!(json, "\"AP8Q\"");
        assert_eq!(serde_json::from_str::<Bytes>(&json).unwrap(), b);
    }

    #[test]
    fn transcripts_are_unambiguous() {
        let mut a = Transcript::new("d");
        a.append_str("x", "ab").append_str("y", "c");
        let mut b = Transcript::new("d");
        b.append_str("x", "a").append_str("y", "bc");
        assert_ne!(a.digest(), b.digest());
    }
}
