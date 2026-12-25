//! The bytes approved by a release publisher. This data-only crate is shared
//! by the Wasm guest and the independent CLI. It contains no signing code.

use serde::{Deserialize, Serialize};

/// Version of the compact JSON encoding. The order of the fields in these
/// structs is part of the wire format. A change requires a new version.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub enum Format {
    /// Version one, in the `release` signature namespace.
    #[serde(rename = "tartan.release.v1")]
    V1,
}

/// What the digest identifies.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// Bytes of a downloadable file.
    #[default]
    File,
    /// Bytes of an OCI image manifest or index.
    Image,
}

/// An exact file or OCI manifest, identified independently of the download host.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Artifact {
    /// Type of artifact.
    pub kind: Kind,
    /// Unique release-local name.
    pub name: String,
    /// Lowercase OCI-style SHA-256 digest.
    pub digest: String,
}

/// The immutable parts of a release. Editorial notes and download locations
/// are outside the statement.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Statement {
    /// Encoding identifier.
    pub format: Format,
    /// Stable repository identity. A new repository at the same path has another ID.
    pub repository_id: String,
    /// Path at signing time.
    pub repository: String,
    /// Project name or `null` for a repository release.
    pub project: Option<String>,
    /// Release version without a tag prefix.
    pub version: String,
    /// Git tag without `refs/tags/`.
    pub tag: String,
    /// Full Git commit ID.
    pub commit: String,
    /// All attachments in ascending, unique name order.
    pub artifacts: Vec<Artifact>,
}

fn hex(value: &str) -> bool {
    value
        .bytes()
        .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

fn named(value: &str, len: usize) -> bool {
    !value.is_empty()
        && value.len() <= len
        && value.trim() == value
        && !value.chars().any(char::is_control)
}

fn segment(value: &str) -> bool {
    named(value, 100)
        && value.as_bytes()[0].is_ascii_alphanumeric()
        && value.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'.' | b'_')
        })
}

impl Statement {
    /// Validate and encode the exact bytes to sign. Never sign a partial list
    /// of artifacts, or reinterpret a new format with old semantics.
    pub fn payload(&self) -> Result<Vec<u8>, &'static str> {
        if !named(&self.repository_id, 128)
            || self.repository.len() > 1024
            || !self.repository.split('/').all(segment)
            || self.project.as_deref().is_some_and(|p| !segment(p))
        {
            return Err("invalid release scope");
        }
        if !named(&self.version, 255)
            || !named(&self.tag, 1024)
            || !matches!(self.commit.len(), 40 | 64)
            || !hex(&self.commit)
        {
            return Err("expected a version, tag and full commit ID");
        }
        if self.artifacts.len() > 100
            || self
                .artifacts
                .windows(2)
                .any(|pair| pair[0].name >= pair[1].name)
        {
            return Err("expected at most 100 artifacts with unique sorted names");
        }
        for artifact in &self.artifacts {
            if !named(&artifact.name, 200)
                || !artifact
                    .digest
                    .strip_prefix("sha256:")
                    .is_some_and(|v| v.len() == 64 && hex(v))
            {
                return Err("each artifact needs a name and a lowercase SHA-256 digest");
            }
        }
        serde_json::to_vec(self).map_err(|_| "could not encode the release statement")
    }
}

/// A portable proof. The signers are derived from the blocks and public PDS
/// proofs. Never trust display names supplied by a download server.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Proof {
    /// Release statement as signed.
    pub statement: Statement,
    /// Tartan signature blocks including the public record references and salts.
    pub signatures: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    const JSON: &str = r#"{"format":"tartan.release.v1","repository_id":"abc","repository":"a/b","project":null,"version":"1.2.3","tag":"v1.2.3","commit":"0123456789012345678901234567890123456789","artifacts":[{"kind":"image","name":"container","digest":"sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"}]}"#;

    #[test]
    fn bytes_are_pinned_and_unordered_or_duplicate_names_are_rejected() {
        let mut release: Statement = serde_json::from_str(JSON).expect("v1");
        assert_eq!(release.payload().expect("valid"), JSON.as_bytes());
        release.artifacts.push(release.artifacts[0].clone());
        assert!(release.payload().is_err());
        release.artifacts[1].name = "a".into();
        assert!(release.payload().is_err());
        release.artifacts.sort_by(|a, b| a.name.cmp(&b.name));
        assert!(release.payload().is_ok());
    }

    #[test]
    fn reject_ambiguous_inputs() {
        for text in [
            JSON.replace("a/b", "../b"),
            JSON.replace("sha256:", "file:"),
            JSON.replace("a/b", "a//b"),
        ] {
            assert!(
                serde_json::from_str::<Statement>(&text)
                    .expect("shape")
                    .payload()
                    .is_err()
            );
        }
        for text in [
            JSON.replace(".v1", ".v2"),
            JSON.replacen('{', r#"{"extra":1,"#, 1),
        ] {
            assert!(serde_json::from_str::<Statement>(&text).is_err());
        }
    }
}
