//! OpenSSH private key parser (`openssh-key-v1`), signer, `SSH_AUTH_SOCK` wire
//! server (`draft-miller-ssh-agent`), and Git `gpg.format = ssh` (`SSHSIG`)
//! helpers.
//!
//! # Security model
//!
//! * All private key material (decoded PEM buffers, private sections, `Ed25519`
//!   seeds, `P-256` scalars, and `RSA` CRT parameters) is strictly wrapped in
//!   [`Zeroizing`] and wiped immediately on drop.
//! * `SSH_AGENTC_REQUEST_IDENTITIES (11)` exposes ONLY unlocked active vault
//!   `#SshKey` items and returns an empty list (`0` identities) when the daemon
//!   is locked.
//! * Every `SSH_AGENTC_SIGN_REQUEST (13)` and IPC SSH sign request is gated by
//!   an explicit [`SshSignPolicy`] hook (defaulting to [`crate::ApprovalHandler`]
//!   with [`crate::ActionKind::SshSign`]).
//! * The Unix domain socket listener reuses [`crate::ipc::UnixSocketListener`]
//!   (`0o700` parent directory, `0o600` socket permissions, `.lock` advisory
//!   file lock, and `peer_cred` same-UID + process verification) and bounds all
//!   incoming frames to [`MAX_SSH_AGENT_FRAME_BYTES`] (1 MiB).

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use base64::Engine as _;
use base64::engine::general_purpose::{
    STANDARD as BASE64_STD, STANDARD_NO_PAD as BASE64_STD_NO_PAD,
};
use dern_core::encoding::sha256;
use p256::ecdsa::SigningKey as P256SigningKey;
use p256::ecdsa::signature::Signer as _;
use ring::rand::SystemRandom;
use ring::rsa::{KeyPairComponents, PublicKeyComponents};
use ring::signature::{
    Ed25519KeyPair, KeyPair as _, RSA_PKCS1_SHA256, RSA_PKCS1_SHA512, RsaKeyPair,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha512};
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _};
use tokio::sync::{Mutex, watch};
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use crate::AgentClient;
use crate::error::{AgentError, Result};
use crate::ipc::{PeerIdentity, PeerPolicy};
use crate::protocol::ActionKind;
use crate::server::{ApprovalHandler, DefaultApprovalHandler};

/// Environment variable read by OpenSSH clients (`ssh`, `ssh-add`, `ssh-keygen`, `git`).
pub const SSH_AGENT_ENV: &str = "SSH_AUTH_SOCK";

/// Environment variable overriding Dern's default SSH agent socket path.
pub const DERN_SSH_AUTH_SOCK_ENV: &str = "DERN_SSH_AUTH_SOCK";

/// Maximum OpenSSH agent wire frame size (1 MiB).
pub const MAX_SSH_AGENT_FRAME_BYTES: usize = 1024 * 1024;

/// Maximum accepted PEM private key size (512 KiB).
const MAX_OPENSSH_PEM_BYTES: usize = 512 * 1024;

/// Maximum number of SSH identities answered in one `SSH_AGENT_IDENTITIES_ANSWER`.
const MAX_IDENTITIES_ANSWER: usize = 1024;

/// OpenSSH agent protocol generic failure (`SSH_AGENT_FAILURE`).
pub const SSH_AGENT_FAILURE: u8 = 5;

/// OpenSSH agent protocol generic success (`SSH_AGENT_SUCCESS`).
pub const SSH_AGENT_SUCCESS: u8 = 6;

/// OpenSSH agent request to list identities (`SSH_AGENTC_REQUEST_IDENTITIES`).
pub const SSH_AGENTC_REQUEST_IDENTITIES: u8 = 11;

/// OpenSSH agent response listing identities (`SSH_AGENT_IDENTITIES_ANSWER`).
pub const SSH_AGENT_IDENTITIES_ANSWER: u8 = 12;

/// OpenSSH agent request to sign data (`SSH_AGENTC_SIGN_REQUEST`).
pub const SSH_AGENTC_SIGN_REQUEST: u8 = 13;

/// OpenSSH agent signature response (`SSH_AGENT_SIGN_RESPONSE`).
pub const SSH_AGENT_SIGN_RESPONSE: u8 = 14;

/// OpenSSH agent extension request (`SSH_AGENTC_EXTENSION`).
pub const SSH_AGENTC_EXTENSION: u8 = 27;

/// Flag requesting `rsa-sha2-256` signature algorithm for `ssh-rsa` keys.
pub const SSH_AGENT_RSA_SHA2_256: u32 = 0x02;

/// Flag requesting `rsa-sha2-512` signature algorithm for `ssh-rsa` keys.
pub const SSH_AGENT_RSA_SHA2_512: u32 = 0x04;

const OPENSSH_KEY_V1_MAGIC: &[u8] = b"openssh-key-v1\0";
const OPENSSH_PRIV_BEGIN: &str = "-----BEGIN OPENSSH PRIVATE KEY-----";
const OPENSSH_PRIV_END: &str = "-----END OPENSSH PRIVATE KEY-----";
const SSHSIG_BEGIN: &str = "-----BEGIN SSH SIGNATURE-----";
const SSHSIG_END: &str = "-----END SSH SIGNATURE-----";
const SSHSIG_MAGIC: &[u8] = b"SSHSIG";
const SSHSIG_VERSION: u32 = 1;

/// Returns the default `SSH_AUTH_SOCK` path (`~/.local/state/dern/ssh-agent.sock`
/// on Unix, or `$DERN_SSH_AUTH_SOCK` if overridden).
pub fn default_ssh_socket_path() -> Result<PathBuf> {
    if let Some(overridden) = std::env::var_os(DERN_SSH_AUTH_SOCK_ENV) {
        let s = overridden.to_string_lossy();
        let trimmed = s.trim();
        if trimmed.is_empty() || trimmed.contains('\0') {
            return Err(AgentError::Ipc(format!(
                "{DERN_SSH_AUTH_SOCK_ENV} must not be empty or contain NUL bytes"
            )));
        }
        return Ok(PathBuf::from(trimmed));
    }

    #[cfg(unix)]
    {
        let home = std::env::var_os("HOME")
            .filter(|v| !v.is_empty())
            .ok_or_else(|| {
                AgentError::Ipc("HOME is not set for default SSH agent socket path".into())
            })?;
        Ok(PathBuf::from(home)
            .join(".local")
            .join("state")
            .join("dern")
            .join("ssh-agent.sock"))
    }

    #[cfg(not(unix))]
    {
        Err(AgentError::Unsupported(
            "OpenSSH SSH_AUTH_SOCK Unix domain socket listener is only supported on Unix platforms"
                .into(),
        ))
    }
}

/// Returns the SSH agent socket path associated with a Dern `home` directory
/// (`<home>/ssh-agent.sock` unless `DERN_SSH_AUTH_SOCK` is set).
#[must_use]
pub fn ssh_socket_path_for_home(home: &Path) -> PathBuf {
    if let Some(overridden) = std::env::var_os(DERN_SSH_AUTH_SOCK_ENV) {
        let s = overridden.to_string_lossy();
        let trimmed = s.trim();
        if !trimmed.is_empty() && !trimmed.contains('\0') {
            return PathBuf::from(trimmed);
        }
    }
    home.join("ssh-agent.sock")
}

/// Supported SSH key algorithms for parsing and signing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SshKeyAlgorithm {
    /// `ssh-ed25519` (`Ed25519`).
    Ed25519,
    /// `ecdsa-sha2-nistp256` (`ECDSA` over NIST `P-256`).
    EcdsaNistP256,
    /// `ssh-rsa` (`RSASSA-PKCS1-v1_5` with `SHA-256` or `SHA-512`).
    Rsa,
}

impl SshKeyAlgorithm {
    /// Canonical `OpenSSH` public key algorithm identifier.
    #[must_use]
    pub const fn ssh_name(self) -> &'static str {
        match self {
            Self::Ed25519 => "ssh-ed25519",
            Self::EcdsaNistP256 => "ecdsa-sha2-nistp256",
            Self::Rsa => "ssh-rsa",
        }
    }
}

impl fmt::Display for SshKeyAlgorithm {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.ssh_name())
    }
}

/// Hash algorithm embedded in `SSHSIG` signatures (`sha256` or `sha512`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SshSigHashAlgorithm {
    /// `SHA-256` (`"sha256"`).
    Sha256,
    /// `SHA-512` (`"sha512"`, `OpenSSH` default).
    #[default]
    Sha512,
}

impl SshSigHashAlgorithm {
    /// Canonical `OpenSSH` `SSHSIG` hash algorithm string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Sha256 => "sha256",
            Self::Sha512 => "sha512",
        }
    }
}

impl fmt::Display for SshSigHashAlgorithm {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Non-secret public SSH identity exposed by an unlocked vault `#SshKey` item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SshIdentity {
    /// Vault holding this `#SshKey` item (`at:space/...`).
    pub vault: String,
    /// Stable item identifier.
    pub item_id: String,
    /// Display name of the `#SshKey` item.
    pub item_name: String,
    /// Parsed SSH key algorithm.
    pub algorithm: SshKeyAlgorithm,
    /// Canonical key type string (`ssh-ed25519`, `ecdsa-sha2-nistp256`, `ssh-rsa`).
    pub key_type: String,
    /// Key comment (`openssh-key-v1` comment, `publicKey` comment, or item name).
    pub comment: String,
    /// Canonical `OpenSSH` wire-encoded public key blob.
    pub public_blob: Vec<u8>,
    /// Single-line `OpenSSH` public key (`<type> <base64> [comment]`).
    pub public_key: String,
    /// `OpenSSH` SHA-256 fingerprint (`SHA256:<base64>`).
    pub fingerprint_sha256: String,
}

impl SshIdentity {
    /// Returns `true` if `selector` matches this key's item ID, item name,
    /// `SHA256:...` fingerprint, full `public_key` line, or base64 public blob.
    #[must_use]
    pub fn matches_selector(&self, selector: &str) -> bool {
        let trimmed = selector.trim();
        if trimmed.is_empty() {
            return false;
        }
        if self.item_id == trimmed
            || self.item_name == trimmed
            || self.fingerprint_sha256 == trimmed
            || self.public_key == trimmed
        {
            return true;
        }
        let blob_b64 = BASE64_STD.encode(&self.public_blob);
        if blob_b64 == trimmed {
            return true;
        }
        if let Ok((kt, blob, _)) = parse_openssh_public_key(trimmed) {
            return kt == self.key_type && blob == self.public_blob;
        }
        false
    }
}

/// Transiently held decrypted `#SshKey` item material, zeroized immediately on drop.
#[derive(Clone)]
pub struct SshKeyEntry {
    /// Vault holding this `#SshKey` item (`at:space/...`).
    pub vault: String,
    /// Stable item identifier.
    pub item_id: String,
    /// Display name of the `#SshKey` item.
    pub item_name: String,
    /// Unencrypted `openssh-key-v1` PEM private key, wiped on drop.
    pub private_key_pem: Zeroizing<String>,
    /// Optional `publicKey` field from the item.
    pub public_key_field: Option<String>,
}

impl fmt::Debug for SshKeyEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SshKeyEntry")
            .field("vault", &self.vault)
            .field("item_id", &self.item_id)
            .field("item_name", &self.item_name)
            .field("private_key_pem", &"[REDACTED]")
            .finish_non_exhaustive()
    }
}

impl Zeroize for SshKeyEntry {
    fn zeroize(&mut self) {
        self.vault.zeroize();
        self.item_id.zeroize();
        self.item_name.zeroize();
        self.private_key_pem.zeroize();
        self.public_key_field.zeroize();
    }
}

impl Drop for SshKeyEntry {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl ZeroizeOnDrop for SshKeyEntry {}

/// Computes the canonical `OpenSSH` `SHA256:...` fingerprint from a wire public
/// key blob, matching `ssh-keygen -lf` and [`dern_core::generate`].
#[must_use]
pub fn ssh_fingerprint_sha256(public_blob: &[u8]) -> String {
    format!("SHA256:{}", BASE64_STD_NO_PAD.encode(sha256(public_blob)))
}

/// Formats a single-line `OpenSSH` public key (`<type> <base64> [comment]`).
pub fn format_ssh_public_key_line(
    key_type: &str,
    public_blob: &[u8],
    comment: &str,
) -> Result<String> {
    let kt = key_type.trim();
    if kt.is_empty() || kt.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(AgentError::InvalidRequest(
            "invalid SSH public key algorithm name".into(),
        ));
    }
    let clean_comment = comment.trim();
    if clean_comment.chars().any(char::is_control) {
        return Err(AgentError::InvalidRequest(
            "SSH key comment must not contain control characters".into(),
        ));
    }
    let b64 = BASE64_STD.encode(public_blob);
    if clean_comment.is_empty() {
        Ok(format!("{kt} {b64}"))
    } else {
        Ok(format!("{kt} {b64} {clean_comment}"))
    }
}

/// Parses a single-line `OpenSSH` public key (`<type> <base64> [comment]`),
/// returning `(key_type, public_blob, comment)`.
pub fn parse_openssh_public_key(line: &str) -> Result<(String, Vec<u8>, String)> {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
        return Err(AgentError::InvalidRequest(
            "SSH public key line must be non-empty single-line text".into(),
        ));
    }
    let mut parts = trimmed.splitn(3, char::is_whitespace);
    let key_type = parts
        .next()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AgentError::InvalidRequest("missing SSH public key type".into()))?;
    let blob_b64 = parts
        .next()
        .map(str::trim_start)
        .and_then(|s| s.split_whitespace().next())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AgentError::InvalidRequest("missing SSH public key payload".into()))?;
    let after_type = trimmed
        .strip_prefix(key_type)
        .map(str::trim_start)
        .unwrap_or_default();
    let comment = after_type
        .strip_prefix(blob_b64)
        .map_or("", str::trim)
        .to_owned();
    let blob = BASE64_STD
        .decode(blob_b64.as_bytes())
        .map_err(|e| AgentError::InvalidRequest(format!("invalid base64 SSH public key: {e}")))?;

    let mut cur = blob.as_slice();
    let inner_type = read_ssh_string(&mut cur)
        .map_err(|_| AgentError::InvalidRequest("malformed SSH public key wire blob".into()))?;
    if inner_type != key_type.as_bytes() {
        return Err(AgentError::InvalidRequest(
            "SSH public key prefix does not match wire algorithm".into(),
        ));
    }
    Ok((key_type.to_owned(), blob, comment))
}

#[derive(Clone)]
struct RsaPrivateMaterial {
    n: Vec<u8>,
    e: Vec<u8>,
    d: Zeroizing<Vec<u8>>,
    p: Zeroizing<Vec<u8>>,
    q: Zeroizing<Vec<u8>>,
    d_p: Zeroizing<Vec<u8>>,
    d_q: Zeroizing<Vec<u8>>,
    q_inv: Zeroizing<Vec<u8>>,
}

impl Zeroize for RsaPrivateMaterial {
    fn zeroize(&mut self) {
        self.d.zeroize();
        self.p.zeroize();
        self.q.zeroize();
        self.d_p.zeroize();
        self.d_q.zeroize();
        self.q_inv.zeroize();
    }
}

enum SshPrivateKeyKind {
    Ed25519 { seed: Zeroizing<[u8; 32]> },
    EcdsaNistP256 { scalar: Zeroizing<[u8; 32]> },
    Rsa(RsaPrivateMaterial),
}

impl Zeroize for SshPrivateKeyKind {
    fn zeroize(&mut self) {
        match self {
            Self::Ed25519 { seed } => seed.zeroize(),
            Self::EcdsaNistP256 { scalar } => scalar.zeroize(),
            Self::Rsa(rsa) => rsa.zeroize(),
        }
    }
}

/// Parsed unencrypted `openssh-key-v1` private key holding all secret material
/// strictly in [`Zeroizing`] memory.
pub struct SshPrivateKey {
    algorithm: SshKeyAlgorithm,
    public_blob: Vec<u8>,
    comment: String,
    kind: SshPrivateKeyKind,
}

impl fmt::Debug for SshPrivateKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SshPrivateKey")
            .field("algorithm", &self.algorithm)
            .field("fingerprint_sha256", &self.fingerprint_sha256())
            .field("comment", &self.comment)
            .field("private_material", &"[REDACTED]")
            .finish_non_exhaustive()
    }
}

impl Zeroize for SshPrivateKey {
    fn zeroize(&mut self) {
        self.kind.zeroize();
        self.comment.zeroize();
    }
}

impl Drop for SshPrivateKey {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl ZeroizeOnDrop for SshPrivateKey {}

impl SshPrivateKey {
    /// Parses an unencrypted `openssh-key-v1` PEM private key (`ssh-ed25519`,
    /// `ecdsa-sha2-nistp256`, or `ssh-rsa`).
    pub fn from_openssh_pem(pem: &str) -> Result<Self> {
        let trimmed = pem.trim();
        if trimmed.len() > MAX_OPENSSH_PEM_BYTES {
            return Err(AgentError::InvalidRequest(
                "OpenSSH private key exceeds maximum size".into(),
            ));
        }
        let after_begin = trimmed
            .strip_prefix(OPENSSH_PRIV_BEGIN)
            .ok_or_else(|| {
                AgentError::InvalidRequest(
                    "missing -----BEGIN OPENSSH PRIVATE KEY----- header".into(),
                )
            })?
            .trim_start();
        let body_raw = after_begin.strip_suffix(OPENSSH_PRIV_END).ok_or_else(|| {
            AgentError::InvalidRequest("missing -----END OPENSSH PRIVATE KEY----- footer".into())
        })?;

        let b64 = Zeroizing::new(
            body_raw
                .chars()
                .filter(|c| !c.is_ascii_whitespace())
                .collect::<String>(),
        );
        if b64.is_empty() {
            return Err(AgentError::InvalidRequest(
                "empty OpenSSH private key payload".into(),
            ));
        }
        let raw = Zeroizing::new(BASE64_STD.decode(b64.as_bytes()).map_err(|e| {
            AgentError::InvalidRequest(format!("invalid base64 in OpenSSH private key: {e}"))
        })?);

        let mut cur = raw.as_slice();
        if !cur.starts_with(OPENSSH_KEY_V1_MAGIC) {
            return Err(AgentError::InvalidRequest(
                "missing openssh-key-v1 magic header".into(),
            ));
        }
        cur = &cur[OPENSSH_KEY_V1_MAGIC.len()..];

        let ciphername = read_ssh_string(&mut cur)?;
        let kdfname = read_ssh_string(&mut cur)?;
        let kdfoptions = read_ssh_string(&mut cur)?;
        if ciphername != b"none" || kdfname != b"none" || !kdfoptions.is_empty() {
            return Err(AgentError::Unsupported(
                "passphrase-encrypted OpenSSH private keys are not supported; store an unencrypted openssh-key-v1 PEM"
                    .into(),
            ));
        }

        let num_keys = read_u32(&mut cur)?;
        if num_keys != 1 {
            return Err(AgentError::InvalidRequest(format!(
                "expected 1 key in openssh-key-v1 container, got {num_keys}"
            )));
        }
        let outer_pub_blob = read_ssh_string(&mut cur)?;
        let priv_section = Zeroizing::new(read_ssh_string(&mut cur)?.to_vec());
        if !cur.is_empty() {
            return Err(AgentError::InvalidRequest(
                "trailing bytes after openssh-key-v1 container".into(),
            ));
        }

        let mut pcur = priv_section.as_slice();
        let checkint1 = read_u32(&mut pcur)?;
        let checkint2 = read_u32(&mut pcur)?;
        if checkint1 != checkint2 {
            return Err(AgentError::InvalidRequest(
                "openssh-key-v1 checkint mismatch".into(),
            ));
        }

        let key_type = read_ssh_string(&mut pcur)?;
        match key_type {
            b"ssh-ed25519" => parse_openssh_ed25519(pcur, priv_section.len(), outer_pub_blob),
            b"ecdsa-sha2-nistp256" => parse_openssh_p256(pcur, priv_section.len(), outer_pub_blob),
            b"ssh-rsa" => parse_openssh_rsa(pcur, priv_section.len(), outer_pub_blob),
            other => Err(AgentError::Unsupported(format!(
                "unsupported OpenSSH key type {}",
                String::from_utf8_lossy(other)
            ))),
        }
    }

    /// Returns the SSH key algorithm.
    #[must_use]
    pub fn algorithm(&self) -> SshKeyAlgorithm {
        self.algorithm
    }

    /// Returns the canonical `OpenSSH` key type string.
    #[must_use]
    pub fn key_type(&self) -> &'static str {
        self.algorithm.ssh_name()
    }

    /// Returns the embedded key comment.
    #[must_use]
    pub fn comment(&self) -> &str {
        &self.comment
    }

    /// Returns the canonical `OpenSSH` wire public key blob.
    #[must_use]
    pub fn ssh_public_blob(&self) -> &[u8] {
        &self.public_blob
    }

    /// Returns the `SHA256:...` fingerprint matching `ssh-keygen -lf`.
    #[must_use]
    pub fn fingerprint_sha256(&self) -> String {
        ssh_fingerprint_sha256(&self.public_blob)
    }

    /// Formats a single-line `OpenSSH` public key string (`<type> <base64> [comment]`).
    pub fn public_key_line(&self, comment_override: Option<&str>) -> Result<String> {
        let comment = comment_override.unwrap_or(&self.comment);
        format_ssh_public_key_line(self.key_type(), &self.public_blob, comment)
    }

    /// Signs `data` and returns the canonical `OpenSSH` wire signature blob
    /// (`string sig_alg || string sig_payload`).
    pub fn sign_wire(&self, data: &[u8], flags: u32) -> Result<Vec<u8>> {
        let unsupported_flags = flags & !(SSH_AGENT_RSA_SHA2_256 | SSH_AGENT_RSA_SHA2_512);
        if unsupported_flags != 0 {
            return Err(AgentError::Unsupported(format!(
                "unsupported SSH agent sign flags: 0x{flags:x}"
            )));
        }
        match &self.kind {
            SshPrivateKeyKind::Ed25519 { seed } => {
                let pair = Ed25519KeyPair::from_seed_unchecked(&**seed)
                    .map_err(|_| AgentError::Crypto("invalid Ed25519 key seed".into()))?;
                let sig = pair.sign(data);
                let mut out = Vec::with_capacity(4 + 11 + 4 + sig.as_ref().len());
                write_ssh_string(&mut out, b"ssh-ed25519");
                write_ssh_string(&mut out, sig.as_ref());
                Ok(out)
            }
            SshPrivateKeyKind::EcdsaNistP256 { scalar } => {
                let signing = P256SigningKey::from_bytes((&**scalar).into())
                    .map_err(|_| AgentError::Crypto("invalid P-256 signing key".into()))?;
                let sig: p256::ecdsa::Signature = signing.sign(data);
                let raw = sig.to_bytes();
                let (r, s) = raw.split_at(32);
                let mut inner = Vec::with_capacity(4 + 33 + 4 + 33);
                write_ssh_mpint(&mut inner, r);
                write_ssh_mpint(&mut inner, s);
                let mut out = Vec::with_capacity(4 + 19 + 4 + inner.len());
                write_ssh_string(&mut out, b"ecdsa-sha2-nistp256");
                write_ssh_string(&mut out, &inner);
                Ok(out)
            }
            SshPrivateKeyKind::Rsa(material) => {
                let (padding, alg_name): (&'static dyn ring::signature::RsaEncoding, &[u8]) =
                    if (flags & SSH_AGENT_RSA_SHA2_512) != 0 {
                        (&RSA_PKCS1_SHA512, b"rsa-sha2-512")
                    } else if (flags & SSH_AGENT_RSA_SHA2_256) != 0 {
                        (&RSA_PKCS1_SHA256, b"rsa-sha2-256")
                    } else {
                        return Err(AgentError::Unsupported(
                            "legacy SHA-1 ssh-rsa signing is disabled; pass SSH_AGENT_RSA_SHA2_256 or SSH_AGENT_RSA_SHA2_512"
                                .into(),
                        ));
                    };
                let pair = build_ring_rsa_keypair(material)?;
                let mut sig = vec![0u8; pair.public().modulus_len()];
                pair.sign(padding, &SystemRandom::new(), data, &mut sig)
                    .map_err(|_| AgentError::Crypto("RSA signature generation failed".into()))?;
                let mut out = Vec::with_capacity(4 + alg_name.len() + 4 + sig.len());
                write_ssh_string(&mut out, alg_name);
                write_ssh_string(&mut out, &sig);
                Ok(out)
            }
        }
    }
}

fn parse_openssh_ed25519(
    mut pcur: &[u8],
    priv_section_len: usize,
    outer_pub_blob: &[u8],
) -> Result<SshPrivateKey> {
    let pub_bytes = read_ssh_string(&mut pcur)?;
    let sk64 = Zeroizing::new(read_ssh_string(&mut pcur)?.to_vec());
    let comment_raw = read_ssh_string(&mut pcur)?;
    verify_openssh_padding(pcur, priv_section_len)?;

    if pub_bytes.len() != 32 || sk64.len() != 64 || &sk64[32..] != pub_bytes {
        return Err(AgentError::InvalidRequest(
            "malformed ssh-ed25519 private key material".into(),
        ));
    }
    let mut seed = Zeroizing::new([0u8; 32]);
    seed.copy_from_slice(&sk64[..32]);
    let pair = Ed25519KeyPair::from_seed_unchecked(&*seed)
        .map_err(|_| AgentError::Crypto("invalid Ed25519 private key seed".into()))?;
    if pair.public_key().as_ref() != pub_bytes {
        return Err(AgentError::Crypto(
            "Ed25519 public key does not match private seed".into(),
        ));
    }
    let mut expected_pub_blob = Vec::with_capacity(4 + 11 + 4 + 32);
    write_ssh_string(&mut expected_pub_blob, b"ssh-ed25519");
    write_ssh_string(&mut expected_pub_blob, pub_bytes);
    if outer_pub_blob != expected_pub_blob.as_slice() {
        return Err(AgentError::InvalidRequest(
            "outer OpenSSH public key does not match Ed25519 private key".into(),
        ));
    }
    let comment = decode_comment(comment_raw)?;
    Ok(SshPrivateKey {
        algorithm: SshKeyAlgorithm::Ed25519,
        public_blob: expected_pub_blob,
        comment,
        kind: SshPrivateKeyKind::Ed25519 { seed },
    })
}

fn parse_openssh_p256(
    mut pcur: &[u8],
    priv_section_len: usize,
    outer_pub_blob: &[u8],
) -> Result<SshPrivateKey> {
    let curve = read_ssh_string(&mut pcur)?;
    if curve != b"nistp256" {
        return Err(AgentError::Unsupported(format!(
            "unsupported ECDSA curve {}; only nistp256 is supported",
            String::from_utf8_lossy(curve)
        )));
    }
    let q = read_ssh_string(&mut pcur)?;
    if q.len() != 65 || q[0] != 0x04 {
        return Err(AgentError::InvalidRequest(
            "malformed uncompressed NIST P-256 public point".into(),
        ));
    }
    let d_mpint = Zeroizing::new(read_ssh_string(&mut pcur)?.to_vec());
    let comment_raw = read_ssh_string(&mut pcur)?;
    verify_openssh_padding(pcur, priv_section_len)?;

    let d_min = parse_positive_mpint(&d_mpint, "P-256 scalar")?;
    if d_min.len() > 32 {
        return Err(AgentError::InvalidRequest(
            "P-256 private scalar exceeds 32 bytes".into(),
        ));
    }
    let mut scalar = Zeroizing::new([0u8; 32]);
    let offset = 32 - d_min.len();
    scalar[offset..].copy_from_slice(&d_min);
    let signing = P256SigningKey::from_bytes((&*scalar).into())
        .map_err(|_| AgentError::Crypto("invalid NIST P-256 private scalar".into()))?;
    if signing.verifying_key().to_sec1_point(false).as_bytes() != q {
        return Err(AgentError::Crypto(
            "P-256 public point does not match private scalar".into(),
        ));
    }
    let mut expected_pub_blob = Vec::with_capacity(4 + 19 + 4 + 8 + 4 + 65);
    write_ssh_string(&mut expected_pub_blob, b"ecdsa-sha2-nistp256");
    write_ssh_string(&mut expected_pub_blob, b"nistp256");
    write_ssh_string(&mut expected_pub_blob, q);
    if outer_pub_blob != expected_pub_blob.as_slice() {
        return Err(AgentError::InvalidRequest(
            "outer OpenSSH public key does not match P-256 private key".into(),
        ));
    }
    let comment = decode_comment(comment_raw)?;
    Ok(SshPrivateKey {
        algorithm: SshKeyAlgorithm::EcdsaNistP256,
        public_blob: expected_pub_blob,
        comment,
        kind: SshPrivateKeyKind::EcdsaNistP256 { scalar },
    })
}

fn parse_openssh_rsa(
    mut pcur: &[u8],
    priv_section_len: usize,
    outer_pub_blob: &[u8],
) -> Result<SshPrivateKey> {
    let n_raw = read_ssh_string(&mut pcur)?;
    let e_raw = read_ssh_string(&mut pcur)?;
    let d_raw = Zeroizing::new(read_ssh_string(&mut pcur)?.to_vec());
    let iqmp_raw = Zeroizing::new(read_ssh_string(&mut pcur)?.to_vec());
    let p_raw = Zeroizing::new(read_ssh_string(&mut pcur)?.to_vec());
    let q_raw = Zeroizing::new(read_ssh_string(&mut pcur)?.to_vec());
    let comment_raw = read_ssh_string(&mut pcur)?;
    verify_openssh_padding(pcur, priv_section_len)?;

    let modulus_n = parse_positive_mpint(n_raw, "RSA modulus n")?.to_vec();
    let pub_exp_e = parse_positive_mpint(e_raw, "RSA exponent e")?.to_vec();
    let priv_exp_d = parse_positive_mpint(&d_raw, "RSA private exponent d")?;
    let q_inv = parse_positive_mpint(&iqmp_raw, "RSA CRT iqmp")?;
    let prime_p = parse_positive_mpint(&p_raw, "RSA prime p")?;
    let prime_q = parse_positive_mpint(&q_raw, "RSA prime q")?;

    let p_minus_1 = big_sub_one(&prime_p)?;
    let q_minus_1 = big_sub_one(&prime_q)?;
    let d_p = big_mod(&priv_exp_d, &p_minus_1)?;
    let d_q = big_mod(&priv_exp_d, &q_minus_1)?;

    let material = RsaPrivateMaterial {
        n: modulus_n,
        e: pub_exp_e,
        d: priv_exp_d,
        p: prime_p,
        q: prime_q,
        d_p,
        d_q,
        q_inv,
    };
    let _pair = build_ring_rsa_keypair(&material)?;

    let mut expected_pub_blob = Vec::with_capacity(16 + material.e.len() + material.n.len());
    write_ssh_string(&mut expected_pub_blob, b"ssh-rsa");
    write_ssh_mpint(&mut expected_pub_blob, &material.e);
    write_ssh_mpint(&mut expected_pub_blob, &material.n);
    if outer_pub_blob != expected_pub_blob.as_slice() {
        return Err(AgentError::InvalidRequest(
            "outer OpenSSH public key does not match RSA private key".into(),
        ));
    }
    let comment = decode_comment(comment_raw)?;
    Ok(SshPrivateKey {
        algorithm: SshKeyAlgorithm::Rsa,
        public_blob: expected_pub_blob,
        comment,
        kind: SshPrivateKeyKind::Rsa(material),
    })
}

fn build_ring_rsa_keypair(mat: &RsaPrivateMaterial) -> Result<RsaKeyPair> {
    let comps = KeyPairComponents {
        public_key: PublicKeyComponents {
            n: mat.n.as_slice(),
            e: mat.e.as_slice(),
        },
        d: mat.d.as_slice(),
        p: mat.p.as_slice(),
        q: mat.q.as_slice(),
        dP: mat.d_p.as_slice(),
        dQ: mat.d_q.as_slice(),
        qInv: mat.q_inv.as_slice(),
    };
    RsaKeyPair::from_components(&comps).map_err(|e| {
        AgentError::InvalidRequest(format!("invalid RSA key components for ring: {e}"))
    })
}

fn decode_comment(raw: &[u8]) -> Result<String> {
    let s = std::str::from_utf8(raw)
        .map_err(|_| AgentError::InvalidRequest("SSH key comment is not valid UTF-8".into()))?;
    if s.chars().any(char::is_control) {
        return Err(AgentError::InvalidRequest(
            "SSH key comment must not contain control characters".into(),
        ));
    }
    Ok(s.trim().to_owned())
}

fn verify_openssh_padding(pad: &[u8], priv_section_len: usize) -> Result<()> {
    if !priv_section_len.is_multiple_of(8) || pad.len() >= 8 {
        return Err(AgentError::InvalidRequest(
            "invalid openssh-key-v1 private section padding length".into(),
        ));
    }
    for (idx, &byte) in pad.iter().enumerate() {
        let expected = u8::try_from(idx + 1).expect("padding length < 8");
        if byte != expected {
            return Err(AgentError::InvalidRequest(
                "invalid openssh-key-v1 private section padding bytes".into(),
            ));
        }
    }
    Ok(())
}

fn parse_positive_mpint(raw: &[u8], label: &str) -> Result<Zeroizing<Vec<u8>>> {
    if raw.is_empty() {
        return Err(AgentError::InvalidRequest(format!(
            "{label} mpint must be positive"
        )));
    }
    if (raw[0] & 0x80) != 0 {
        return Err(AgentError::InvalidRequest(format!(
            "{label} mpint must not be negative"
        )));
    }
    let stripped = match raw.iter().position(|&b| b != 0) {
        Some(pos) => &raw[pos..],
        None => {
            return Err(AgentError::InvalidRequest(format!(
                "{label} mpint must be non-zero"
            )));
        }
    };
    Ok(Zeroizing::new(stripped.to_vec()))
}

fn big_sub_one(val: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
    if val.is_empty() || val.iter().all(|&b| b == 0) {
        return Err(AgentError::InvalidRequest(
            "RSA prime must be greater than 1".into(),
        ));
    }
    let mut out = Zeroizing::new(val.to_vec());
    for slot in out.iter_mut().rev() {
        if *slot > 0 {
            *slot -= 1;
            break;
        }
        *slot = 0xff;
    }
    let first_nz = out
        .iter()
        .position(|&b| b != 0)
        .ok_or_else(|| AgentError::InvalidRequest("RSA prime must be greater than 1".into()))?;
    if first_nz > 0 {
        let trimmed = Zeroizing::new(out[first_nz..].to_vec());
        return Ok(trimmed);
    }
    Ok(out)
}

fn big_mod(dividend: &[u8], modulus: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
    if modulus.is_empty() || modulus.iter().all(|&b| b == 0) {
        return Err(AgentError::InvalidRequest(
            "RSA modulus/prime is zero".into(),
        ));
    }
    let mut rem = Zeroizing::new(vec![0u8; modulus.len()]);
    for &byte in dividend {
        for bit_idx in (0..8).rev() {
            let mut carry = (byte >> bit_idx) & 1;
            for slot in rem.iter_mut().rev() {
                let next_carry = *slot >> 7;
                *slot = (*slot << 1) | carry;
                carry = next_carry;
            }
            if carry != 0 || rem.as_slice() >= modulus {
                let mut borrow = 0i16;
                for (r, &m) in rem.iter_mut().rev().zip(modulus.iter().rev()) {
                    let diff = i16::from(*r) - i16::from(m) - borrow;
                    if diff < 0 {
                        *r = u8::try_from(diff + 256).expect("remainder byte in range");
                        borrow = 1;
                    } else {
                        *r = u8::try_from(diff).expect("remainder byte in range");
                        borrow = 0;
                    }
                }
            }
        }
    }
    let first_nz = rem.iter().position(|&b| b != 0);
    match first_nz {
        Some(pos) => Ok(Zeroizing::new(rem[pos..].to_vec())),
        None => Ok(Zeroizing::new(vec![0])),
    }
}

fn read_u32(cur: &mut &[u8]) -> Result<u32> {
    if cur.len() < 4 {
        return Err(AgentError::Protocol(
            "unexpected EOF reading SSH u32".into(),
        ));
    }
    let (head, rest) = cur.split_at(4);
    *cur = rest;
    Ok(u32::from_be_bytes([head[0], head[1], head[2], head[3]]))
}

fn read_ssh_string<'a>(cur: &mut &'a [u8]) -> Result<&'a [u8]> {
    let len = usize::try_from(read_u32(cur)?)
        .map_err(|_| AgentError::Protocol("SSH string length exceeds platform usize".into()))?;
    if cur.len() < len {
        return Err(AgentError::Protocol(
            "unexpected EOF reading SSH string".into(),
        ));
    }
    let (head, rest) = cur.split_at(len);
    *cur = rest;
    Ok(head)
}

fn write_ssh_string(buf: &mut Vec<u8>, data: &[u8]) {
    let len = u32::try_from(data.len()).expect("SSH string length fits u32");
    buf.extend_from_slice(&len.to_be_bytes());
    buf.extend_from_slice(data);
}

fn write_ssh_mpint(buf: &mut Vec<u8>, unsigned_be: &[u8]) {
    let Some(first_nz) = unsigned_be.iter().position(|&b| b != 0) else {
        buf.extend_from_slice(&0u32.to_be_bytes());
        return;
    };
    let sig = &unsigned_be[first_nz..];
    let needs_pad = (sig[0] & 0x80) != 0;
    let total = sig.len() + usize::from(needs_pad);
    let len = u32::try_from(total).expect("mpint fits u32");
    buf.extend_from_slice(&len.to_be_bytes());
    if needs_pad {
        buf.push(0x00);
    }
    buf.extend_from_slice(sig);
}

/// Inspects an incoming `SSH_AGENTC_SIGN_REQUEST` payload to check whether it is
/// an `OpenSSH` `SSHSIG` preamble, returning the namespace (such as `"git"`).
#[must_use]
pub fn inspect_sshsig_namespace(data: &[u8]) -> Option<String> {
    let mut cur = data.strip_prefix(SSHSIG_MAGIC)?;
    let ns = read_ssh_string(&mut cur).ok()?;
    let reserved = read_ssh_string(&mut cur).ok()?;
    let hash_alg = read_ssh_string(&mut cur).ok()?;
    let digest = read_ssh_string(&mut cur).ok()?;
    if !cur.is_empty() || !reserved.is_empty() {
        return None;
    }
    match hash_alg {
        b"sha256" if digest.len() == 32 => {}
        b"sha512" if digest.len() == 64 => {}
        _ => return None,
    }
    let ns_str = std::str::from_utf8(ns).ok()?;
    if ns_str.is_empty() || ns_str.chars().any(char::is_control) {
        return None;
    }
    Some(ns_str.to_owned())
}

/// Builds the exact byte buffer signed by an SSH key when creating an `SSHSIG`
/// v1 signature (`"SSHSIG" || string namespace || string "" || string hash_alg || string H(payload)`).
pub fn build_sshsig_signed_data(
    namespace: &str,
    hash_alg: SshSigHashAlgorithm,
    payload: &[u8],
) -> Result<Vec<u8>> {
    validate_sshsig_namespace(namespace)?;
    let digest: Vec<u8> = match hash_alg {
        SshSigHashAlgorithm::Sha256 => sha256(payload).to_vec(),
        SshSigHashAlgorithm::Sha512 => Sha512::digest(payload).to_vec(),
    };
    let mut out = Vec::with_capacity(SSHSIG_MAGIC.len() + 32 + namespace.len() + digest.len());
    out.extend_from_slice(SSHSIG_MAGIC);
    write_ssh_string(&mut out, namespace.as_bytes());
    write_ssh_string(&mut out, b"");
    write_ssh_string(&mut out, hash_alg.as_str().as_bytes());
    write_ssh_string(&mut out, &digest);
    Ok(out)
}

/// Packages an `OpenSSH` wire signature blob into standard `-----BEGIN SSH SIGNATURE-----`
/// (`SSHSIG` v1) PEM armor compatible with `ssh-keygen -Y verify` and `git verify-commit`.
pub fn create_ssh_sig_armor(
    public_blob: &[u8],
    namespace: &str,
    hash_alg: SshSigHashAlgorithm,
    signature_blob: &[u8],
) -> Result<String> {
    validate_sshsig_namespace(namespace)?;
    if public_blob.is_empty() || signature_blob.is_empty() {
        return Err(AgentError::InvalidRequest(
            "SSHSIG requires non-empty public key and signature blobs".into(),
        ));
    }
    let mut body = Vec::with_capacity(
        SSHSIG_MAGIC.len() + 4 + 24 + public_blob.len() + namespace.len() + signature_blob.len(),
    );
    body.extend_from_slice(SSHSIG_MAGIC);
    body.extend_from_slice(&SSHSIG_VERSION.to_be_bytes());
    write_ssh_string(&mut body, public_blob);
    write_ssh_string(&mut body, namespace.as_bytes());
    write_ssh_string(&mut body, b"");
    write_ssh_string(&mut body, hash_alg.as_str().as_bytes());
    write_ssh_string(&mut body, signature_blob);

    let encoded = BASE64_STD.encode(&body);
    let mut pem = String::with_capacity(encoded.len() + 80);
    pem.push_str(SSHSIG_BEGIN);
    pem.push('\n');
    for chunk in encoded.as_bytes().chunks(70) {
        pem.push_str(std::str::from_utf8(chunk).expect("base64 is valid ASCII"));
        pem.push('\n');
    }
    pem.push_str(SSHSIG_END);
    pem.push('\n');
    Ok(pem)
}

fn validate_sshsig_namespace(namespace: &str) -> Result<()> {
    if namespace.is_empty() || namespace.len() > 256 || namespace.chars().any(char::is_control) {
        return Err(AgentError::InvalidRequest(
            "SSHSIG namespace must be 1..=256 non-control characters".into(),
        ));
    }
    Ok(())
}

/// Signs `payload` directly with an [`SshPrivateKey`] and returns an armored
/// `SSHSIG` v1 signature (`-----BEGIN SSH SIGNATURE-----...`).
pub fn sign_sshsig_with_key(
    key: &SshPrivateKey,
    namespace: &str,
    hash_alg: SshSigHashAlgorithm,
    payload: &[u8],
) -> Result<String> {
    let signed_data = build_sshsig_signed_data(namespace, hash_alg, payload)?;
    let flags = match key.algorithm() {
        SshKeyAlgorithm::Rsa => match hash_alg {
            SshSigHashAlgorithm::Sha256 => SSH_AGENT_RSA_SHA2_256,
            SshSigHashAlgorithm::Sha512 => SSH_AGENT_RSA_SHA2_512,
        },
        SshKeyAlgorithm::Ed25519 | SshKeyAlgorithm::EcdsaNistP256 => 0,
    };
    let sig_blob = key.sign_wire(&signed_data, flags)?;
    create_ssh_sig_armor(key.ssh_public_blob(), namespace, hash_alg, &sig_blob)
}

/// Signs a Git commit or tag payload via an unlocked [`AgentClient`] session,
/// gating through `SshSignPolicy` / `ApprovalHandler` and producing standard
/// `-----BEGIN SSH SIGNATURE-----` (`SSHSIG` v1, namespace `"git"`).
pub async fn sign_git_commit_payload(
    client: &mut AgentClient,
    key_id: &str,
    payload: &[u8],
    hash_alg: SshSigHashAlgorithm,
) -> Result<String> {
    client
        .sign_git_commit_payload(key_id, payload, hash_alg)
        .await
}

/// Structured Git `gpg.format = ssh` configuration guidance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitSshSignConfig {
    /// INI snippet suitable for `~/.gitconfig`.
    pub gitconfig: String,
    /// Equivalent `git config --global` commands (shell-quoted).
    pub shell_commands: Vec<String>,
    /// Line for `allowed_signers` when a principal is provided.
    pub allowed_signers_entry: Option<String>,
    /// `export SSH_AUTH_SOCK=...` line when a socket path is provided.
    pub env_export: Option<String>,
}

/// Builds structured Git `gpg.format = ssh` configuration from an `OpenSSH`
/// public key line, optional `allowed_signers` principal, and optional socket
/// / `allowed_signers` paths.
pub fn git_ssh_sign_config(
    public_key_line: &str,
    principal: Option<&str>,
    ssh_auth_sock: Option<&Path>,
    allowed_signers_path: Option<&Path>,
) -> Result<GitSshSignConfig> {
    let (kt, blob, comment) = parse_openssh_public_key(public_key_line)?;
    let canonical_line = format_ssh_public_key_line(&kt, &blob, &comment)?;
    let b64_only = BASE64_STD.encode(&blob);
    let signing_key_value = if comment.is_empty() {
        format!("{kt} {b64_only}")
    } else {
        canonical_line.clone()
    };

    let mut gitconfig = format!(
        "[gpg]\n\tformat = ssh\n[user]\n\tsigningkey = {signing_key_value}\n[commit]\n\tgpgsign = true\n[tag]\n\tgpgsign = true\n"
    );
    let mut shell_commands = vec![
        "git config --global gpg.format ssh".to_owned(),
        format!(
            "git config --global user.signingkey {}",
            shell_single_quote(&signing_key_value)
        ),
        "git config --global commit.gpgsign true".to_owned(),
        "git config --global tag.gpgsign true".to_owned(),
    ];

    if let Some(signers_path) = allowed_signers_path {
        use std::fmt::Write as _;
        let path_str = sanitize_path_str(signers_path)?;
        let _ = writeln!(
            gitconfig,
            "[gpg \"ssh\"]\n\tallowedSignersFile = {path_str}"
        );
        shell_commands.push(format!(
            "git config --global gpg.ssh.allowedSignersFile {}",
            shell_single_quote(&path_str)
        ));
    }

    let allowed_signers_entry = match principal.map(str::trim).filter(|s| !s.is_empty()) {
        Some(p) => {
            if p.chars().any(|c| c.is_control() || c.is_whitespace()) {
                return Err(AgentError::InvalidRequest(
                    "allowed_signers principal must not contain whitespace or control characters"
                        .into(),
                ));
            }
            Some(format!("{p} {kt} {b64_only}"))
        }
        None => None,
    };

    let env_export = match ssh_auth_sock {
        Some(sock) => {
            let s = sanitize_path_str(sock)?;
            Some(format!("export {SSH_AGENT_ENV}={}", shell_single_quote(&s)))
        }
        None => None,
    };

    Ok(GitSshSignConfig {
        gitconfig,
        shell_commands,
        allowed_signers_entry,
        env_export,
    })
}

/// Renders a copy-pasteable Git `gpg.format = ssh` configuration snippet for
/// an [`SshIdentity`].
pub fn git_ssh_sign_config_snippet(
    identity: &SshIdentity,
    ssh_auth_sock: Option<&Path>,
    allowed_signers_path: Option<&Path>,
) -> Result<String> {
    let cfg = git_ssh_sign_config(
        &identity.public_key,
        None,
        ssh_auth_sock,
        allowed_signers_path,
    )?;
    let mut out = String::new();
    if let Some(exp) = &cfg.env_export {
        out.push_str("# Export Dern OpenSSH agent socket:\n");
        out.push_str(exp);
        out.push_str("\n\n");
    }
    out.push_str("# Shell setup commands:\n");
    for cmd in &cfg.shell_commands {
        out.push_str(cmd);
        out.push('\n');
    }
    out.push_str("\n# Or add to ~/.gitconfig:\n");
    out.push_str(&cfg.gitconfig);
    Ok(out)
}

fn sanitize_path_str(path: &Path) -> Result<String> {
    let s = path.display().to_string();
    if s.chars().any(char::is_control) {
        return Err(AgentError::InvalidRequest(
            "path must not contain control characters".into(),
        ));
    }
    Ok(s)
}

fn shell_single_quote(s: &str) -> String {
    let escaped = s.replace('\'', "'\\''");
    format!("'{escaped}'")
}

/// Context passed to [`SshSignPolicy`] before any SSH signature is produced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SshSignPolicyRequest {
    /// Vault holding the `#SshKey` item.
    pub vault: String,
    /// Stable item identifier.
    pub item_id: String,
    /// Display name of the `#SshKey` item.
    pub item_name: String,
    /// SSH key algorithm name (`ssh-ed25519`, `ecdsa-sha2-nistp256`, `ssh-rsa`).
    pub key_type: String,
    /// `SHA256:...` fingerprint of the key.
    pub fingerprint_sha256: String,
    /// Parsed `SSHSIG` namespace (for example `"git"`), if the payload is an `SSHSIG` preamble.
    pub sshsig_namespace: Option<String>,
    /// `SSH_AGENTC_SIGN_REQUEST` flags (`0x02` / `0x04`).
    pub flags: u32,
    /// Byte length of the challenge/payload to sign.
    pub payload_len: usize,
    /// Authenticated peer process metadata on `SSH_AUTH_SOCK`, if available.
    pub peer: Option<PeerIdentity>,
}

/// Explicit authorization hook gating every SSH sign operation.
#[async_trait]
pub trait SshSignPolicy: Send + Sync {
    /// Returns `Ok(true)` to permit signing or `Ok(false)` to deny it.
    async fn authorize_ssh_sign(&self, req: &SshSignPolicyRequest) -> Result<bool>;
}

/// Adapts [`crate::server::ApprovalHandler`] into [`SshSignPolicy`], routing
/// SSH sign approvals through [`ActionKind::SshSign`].
pub struct ApprovalHandlerSshPolicy {
    handler: Arc<dyn ApprovalHandler>,
}

impl ApprovalHandlerSshPolicy {
    /// Wraps an [`ApprovalHandler`] as an [`SshSignPolicy`].
    #[must_use]
    pub fn new(handler: Arc<dyn ApprovalHandler>) -> Self {
        Self { handler }
    }
}

impl Default for ApprovalHandlerSshPolicy {
    fn default() -> Self {
        Self::new(Arc::new(DefaultApprovalHandler::default()))
    }
}

#[async_trait]
impl SshSignPolicy for ApprovalHandlerSshPolicy {
    async fn authorize_ssh_sign(&self, req: &SshSignPolicyRequest) -> Result<bool> {
        let scope = req.sshsig_namespace.as_deref().map_or_else(
            || format!("SSH challenge ({} bytes)", req.payload_len),
            |ns| format!("SSHSIG payload (namespace: {ns})"),
        );
        let peer_desc = req.peer.as_ref().and_then(|p| {
            let exe = p
                .executable
                .as_ref()
                .map(|path| path.display().to_string())
                .or_else(|| p.process_name.clone());
            match (exe, p.pid) {
                (Some(e), Some(pid)) => Some(format!(" for {e} (pid {pid})")),
                (Some(e), None) => Some(format!(" for {e}")),
                (None, Some(pid)) => Some(format!(" for pid {pid}")),
                (None, None) => None,
            }
        });
        let summary = format!(
            "Sign {scope} with {} key {:?} ({}){}",
            req.key_type,
            req.item_name,
            req.fingerprint_sha256,
            peer_desc.unwrap_or_default()
        );
        self.handler
            .approve(
                ActionKind::SshSign,
                &summary,
                None,
                Some(&req.vault),
                Some(&req.item_name),
                None,
            )
            .await
    }
}

/// Backend queried by [`SshAgentServer`] to list identities and sign payloads.
#[async_trait]
pub trait SshAgentBackend: Send + Sync {
    /// Lists unlocked active `#SshKey` identities. Must return empty when locked.
    async fn list_identities(&self) -> Result<Vec<SshIdentity>>;

    /// Signs `data` using the unlocked `#SshKey` matching `public_blob` and wire `flags`.
    async fn sign_raw(
        &self,
        public_blob: &[u8],
        data: &[u8],
        flags: u32,
        peer: Option<&PeerIdentity>,
    ) -> Result<Vec<u8>>;
}

/// [`SshAgentBackend`] forwarding `SSH_AUTH_SOCK` requests over OS-authenticated
/// Dern IPC to a running [`crate::AgentServer`].
pub struct AgentClientSshBackend {
    ipc_socket_path: PathBuf,
    client: Mutex<Option<AgentClient>>,
}

impl AgentClientSshBackend {
    /// Creates a backend connecting to the `dern-agent` IPC socket at `ipc_socket_path`.
    #[must_use]
    pub fn new(ipc_socket_path: impl Into<PathBuf>) -> Self {
        Self {
            ipc_socket_path: ipc_socket_path.into(),
            client: Mutex::new(None),
        }
    }
}

#[async_trait]
impl SshAgentBackend for AgentClientSshBackend {
    async fn list_identities(&self) -> Result<Vec<SshIdentity>> {
        let mut guard = self.client.lock().await;
        if let Some(c) = guard.as_mut() {
            match c.list_identities().await {
                Ok(list) => return Ok(list),
                Err(AgentError::Locked) => return Ok(Vec::new()),
                Err(AgentError::Ipc(_) | AgentError::Io(_)) => {
                    *guard = None;
                }
                Err(e) => return Err(e),
            }
        }
        let mut fresh = AgentClient::connect(&self.ipc_socket_path).await?;
        match fresh.list_identities().await {
            Ok(list) => {
                *guard = Some(fresh);
                Ok(list)
            }
            Err(AgentError::Locked) => {
                *guard = Some(fresh);
                Ok(Vec::new())
            }
            Err(e) => Err(e),
        }
    }

    async fn sign_raw(
        &self,
        public_blob: &[u8],
        data: &[u8],
        flags: u32,
        _peer: Option<&PeerIdentity>,
    ) -> Result<Vec<u8>> {
        let selector = BASE64_STD.encode(public_blob);
        let mut guard = self.client.lock().await;
        if let Some(c) = guard.as_mut() {
            match c.sign_with_key(&selector, data, flags).await {
                Ok(sig) => return Ok(sig),
                Err(AgentError::Ipc(_) | AgentError::Io(_)) => {
                    *guard = None;
                }
                Err(e) => return Err(e),
            }
        }
        let mut fresh = AgentClient::connect(&self.ipc_socket_path).await?;
        let sig = fresh.sign_with_key(&selector, data, flags).await?;
        *guard = Some(fresh);
        Ok(sig)
    }
}

/// Standalone OpenSSH `SSH_AUTH_SOCK` (`draft-miller-ssh-agent`) Unix domain
/// socket server.
pub struct SshAgentServer {
    socket_path: PathBuf,
    backend: Arc<dyn SshAgentBackend>,
    policy: Option<Arc<dyn SshSignPolicy>>,
    #[cfg(unix)]
    listener: crate::ipc::UnixSocketListener,
    #[cfg(unix)]
    peer_policy: PeerPolicy,
}

impl SshAgentServer {
    /// Binds a `0o600` OpenSSH agent Unix socket at `socket_path` inside a
    /// `0o700` directory with default same-UID peer authentication.
    pub fn bind(socket_path: impl AsRef<Path>, backend: Arc<dyn SshAgentBackend>) -> Result<Self> {
        Self::with_peer_policy(socket_path, backend, PeerPolicy::default())
    }

    /// Binds a `0o600` OpenSSH agent Unix socket with an explicit [`PeerPolicy`].
    pub fn with_peer_policy(
        socket_path: impl AsRef<Path>,
        backend: Arc<dyn SshAgentBackend>,
        peer_policy: PeerPolicy,
    ) -> Result<Self> {
        #[cfg(unix)]
        {
            let listener = crate::ipc::UnixSocketListener::bind(socket_path.as_ref())?;
            Ok(Self {
                socket_path: listener.socket_path().to_path_buf(),
                backend,
                policy: None,
                listener,
                peer_policy,
            })
        }
        #[cfg(not(unix))]
        {
            let _ = (socket_path, backend, peer_policy);
            Err(AgentError::Unsupported(
                "OpenSSH Unix domain socket SSH_AUTH_SOCK listener requires a Unix platform (macOS/Linux)"
                    .into(),
            ))
        }
    }

    /// Binds an OpenSSH agent socket at `ssh_socket_path` backed over Dern IPC
    /// by a running `dern-agent` at `agent_ipc_path`.
    pub fn connect_to_agent(
        ssh_socket_path: impl AsRef<Path>,
        agent_ipc_path: impl AsRef<Path>,
    ) -> Result<Self> {
        let backend = Arc::new(AgentClientSshBackend::new(agent_ipc_path.as_ref()));
        Self::bind(ssh_socket_path, backend)
    }

    /// Attaches an additional [`SshSignPolicy`] checked by [`SshAgentServer`]
    /// prior to calling [`SshAgentBackend::sign_raw`].
    #[must_use]
    pub fn with_sign_policy(mut self, policy: Arc<dyn SshSignPolicy>) -> Self {
        self.policy = Some(policy);
        self
    }

    /// Returns the bound `SSH_AUTH_SOCK` path.
    #[must_use]
    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }

    /// Runs the SSH agent accept loop on a background Tokio task and returns a
    /// management [`SshAgentHandle`].
    #[must_use]
    pub fn spawn(self) -> SshAgentHandle {
        let socket_path = self.socket_path.clone();
        let backend = Arc::clone(&self.backend);
        let policy = self.policy.clone();
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let task = tokio::spawn(async move { self.serve(shutdown_rx).await });
        SshAgentHandle {
            socket_path,
            backend,
            policy,
            shutdown_tx,
            task: Some(task),
        }
    }

    /// Serves incoming OpenSSH agent connections until `shutdown` becomes `true`.
    pub async fn serve(self, mut shutdown: watch::Receiver<bool>) -> Result<()> {
        #[cfg(unix)]
        {
            let Self {
                mut listener,
                backend,
                policy,
                peer_policy,
                ..
            } = self;
            loop {
                tokio::select! {
                    accept_res = listener.accept_verified(&peer_policy) => {
                        if let Ok((stream, peer)) = accept_res {
                            let b = Arc::clone(&backend);
                            let p = policy.clone();
                            tokio::spawn(async move {
                                let _ = handle_ssh_agent_stream(
                                    stream,
                                    Some(peer),
                                    b.as_ref(),
                                    p.as_deref(),
                                )
                                .await;
                            });
                        }
                    }
                    changed = shutdown.changed() => {
                        if changed.is_err() || *shutdown.borrow() {
                            break;
                        }
                    }
                }
            }
            drop(listener);
            Ok(())
        }
        #[cfg(not(unix))]
        {
            let _ = &mut shutdown;
            Err(AgentError::Unsupported(
                "OpenSSH Unix domain socket SSH_AUTH_SOCK listener requires a Unix platform".into(),
            ))
        }
    }
}

/// Handle to a running [`SshAgentServer`] task plus direct identity & signing helpers.
pub struct SshAgentHandle {
    socket_path: PathBuf,
    backend: Arc<dyn SshAgentBackend>,
    policy: Option<Arc<dyn SshSignPolicy>>,
    shutdown_tx: watch::Sender<bool>,
    task: Option<tokio::task::JoinHandle<Result<()>>>,
}

impl SshAgentHandle {
    /// Returns the bound `SSH_AUTH_SOCK` socket path.
    #[must_use]
    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }

    /// Lists unlocked active `#SshKey` identities visible to this SSH agent.
    pub async fn list_identities(&self) -> Result<Vec<SshIdentity>> {
        self.backend.list_identities().await
    }

    /// Signs `data` with the unlocked key matching `key_id` (name, ID,
    /// `SHA256:...` fingerprint, or OpenSSH public key).
    pub async fn sign_with_key(&self, key_id: &str, data: &[u8], flags: u32) -> Result<Vec<u8>> {
        let identities = self.backend.list_identities().await?;
        let identity = resolve_unique_identity(&identities, key_id)?;
        if let Some(policy) = &self.policy {
            let policy_req = SshSignPolicyRequest {
                vault: identity.vault.clone(),
                item_id: identity.item_id.clone(),
                item_name: identity.item_name.clone(),
                key_type: identity.key_type.clone(),
                fingerprint_sha256: identity.fingerprint_sha256.clone(),
                sshsig_namespace: inspect_sshsig_namespace(data),
                flags,
                payload_len: data.len(),
                peer: None,
            };
            if !policy.authorize_ssh_sign(&policy_req).await? {
                return Err(AgentError::ActionDenied(
                    "SSH signature denied by policy".into(),
                ));
            }
        }
        self.backend
            .sign_raw(&identity.public_blob, data, flags, None)
            .await
    }

    /// Signs a Git commit/tag payload through this SSH agent handle, returning
    /// standard `-----BEGIN SSH SIGNATURE-----` (`SSHSIG` v1, namespace `"git"`).
    pub async fn sign_git_commit_payload(
        &self,
        key_id: &str,
        payload: &[u8],
        hash_alg: SshSigHashAlgorithm,
    ) -> Result<String> {
        let identities = self.backend.list_identities().await?;
        let identity = resolve_unique_identity(&identities, key_id)?;
        let signed_data = build_sshsig_signed_data("git", hash_alg, payload)?;
        let flags = match identity.algorithm {
            SshKeyAlgorithm::Rsa => match hash_alg {
                SshSigHashAlgorithm::Sha256 => SSH_AGENT_RSA_SHA2_256,
                SshSigHashAlgorithm::Sha512 => SSH_AGENT_RSA_SHA2_512,
            },
            SshKeyAlgorithm::Ed25519 | SshKeyAlgorithm::EcdsaNistP256 => 0,
        };
        let sig_blob = self
            .sign_with_key(&identity.fingerprint_sha256, &signed_data, flags)
            .await?;
        create_ssh_sig_armor(&identity.public_blob, "git", hash_alg, &sig_blob)
    }

    /// Signals the SSH agent server task to shut down and remove its socket.
    pub fn shutdown(&self) {
        let _ = self.shutdown_tx.send(true);
    }

    /// Signals shutdown and waits for the background server task to finish.
    pub async fn wait(mut self) -> Result<()> {
        self.shutdown();
        if let Some(task) = self.task.take() {
            task.await
                .map_err(|e| AgentError::Ipc(format!("SSH agent task panicked: {e}")))??;
        }
        Ok(())
    }
}

impl Drop for SshAgentHandle {
    fn drop(&mut self) {
        let _ = self.shutdown_tx.send(true);
    }
}

/// Resolves a unique [`SshIdentity`] from a selector (item ID, item name,
/// `SHA256:...` fingerprint, or OpenSSH public key).
pub fn resolve_unique_identity<'a>(
    identities: &'a [SshIdentity],
    selector: &str,
) -> Result<&'a SshIdentity> {
    let matches: Vec<&SshIdentity> = identities
        .iter()
        .filter(|id| id.matches_selector(selector))
        .collect();
    match matches.len() {
        0 => Err(AgentError::NotFound(format!("SSH key {selector:?}"))),
        1 => Ok(matches[0]),
        _ => Err(AgentError::InvalidRequest(format!(
            "multiple SSH keys match {selector:?}; pass fingerprint or item ID"
        ))),
    }
}

/// Serves `draft-miller-ssh-agent` wire frames over an already-accepted async stream.
pub async fn handle_ssh_agent_stream<S>(
    mut stream: S,
    peer: Option<PeerIdentity>,
    backend: &dyn SshAgentBackend,
    policy: Option<&dyn SshSignPolicy>,
) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    while let Some(frame) = read_ssh_agent_frame(&mut stream).await? {
        let resp = process_ssh_agent_message(&frame, peer.as_ref(), backend, policy).await;
        write_ssh_agent_frame(&mut stream, &resp).await?;
    }
    Ok(())
}

async fn process_ssh_agent_message(
    frame: &[u8],
    peer: Option<&PeerIdentity>,
    backend: &dyn SshAgentBackend,
    policy: Option<&dyn SshSignPolicy>,
) -> Vec<u8> {
    let Some((&msg_type, payload)) = frame.split_first() else {
        return vec![SSH_AGENT_FAILURE];
    };
    match msg_type {
        SSH_AGENTC_REQUEST_IDENTITIES => {
            if !payload.is_empty() {
                return vec![SSH_AGENT_FAILURE];
            }
            match backend.list_identities().await {
                Ok(identities) => encode_identities_answer(&identities),
                Err(_) => vec![SSH_AGENT_FAILURE],
            }
        }
        SSH_AGENTC_SIGN_REQUEST => {
            let mut cur = payload;
            let Ok(key_blob) = read_ssh_string(&mut cur) else {
                return vec![SSH_AGENT_FAILURE];
            };
            let Ok(data) = read_ssh_string(&mut cur) else {
                return vec![SSH_AGENT_FAILURE];
            };
            let Ok(flags) = read_u32(&mut cur) else {
                return vec![SSH_AGENT_FAILURE];
            };
            if !cur.is_empty() {
                return vec![SSH_AGENT_FAILURE];
            }
            if let Some(pol) = policy {
                let Ok(identities) = backend.list_identities().await else {
                    return vec![SSH_AGENT_FAILURE];
                };
                let Some(identity) = identities.iter().find(|id| id.public_blob == key_blob) else {
                    return vec![SSH_AGENT_FAILURE];
                };
                let policy_req = SshSignPolicyRequest {
                    vault: identity.vault.clone(),
                    item_id: identity.item_id.clone(),
                    item_name: identity.item_name.clone(),
                    key_type: identity.key_type.clone(),
                    fingerprint_sha256: identity.fingerprint_sha256.clone(),
                    sshsig_namespace: inspect_sshsig_namespace(data),
                    flags,
                    payload_len: data.len(),
                    peer: peer.cloned(),
                };
                match pol.authorize_ssh_sign(&policy_req).await {
                    Ok(true) => {}
                    Ok(false) | Err(_) => return vec![SSH_AGENT_FAILURE],
                }
            }
            match backend.sign_raw(key_blob, data, flags, peer).await {
                Ok(sig_blob) => encode_sign_response(&sig_blob),
                Err(_) => vec![SSH_AGENT_FAILURE],
            }
        }
        SSH_AGENTC_EXTENSION => {
            // Gracefully report failure for session-bind@openssh.com and other
            // optional OpenSSH extensions so clients degrade without failing.
            vec![SSH_AGENT_FAILURE]
        }
        _ => vec![SSH_AGENT_FAILURE],
    }
}

fn encode_identities_answer(identities: &[SshIdentity]) -> Vec<u8> {
    let count = identities.len().min(MAX_IDENTITIES_ANSWER);
    let mut out = Vec::with_capacity(5 + count * 96);
    out.push(SSH_AGENT_IDENTITIES_ANSWER);
    let nkeys = u32::try_from(count).expect("bounded identities count fits u32");
    out.extend_from_slice(&nkeys.to_be_bytes());
    for id in identities.iter().take(count) {
        write_ssh_string(&mut out, &id.public_blob);
        write_ssh_string(&mut out, id.comment.as_bytes());
    }
    out
}

fn encode_sign_response(sig_blob: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(5 + sig_blob.len());
    out.push(SSH_AGENT_SIGN_RESPONSE);
    write_ssh_string(&mut out, sig_blob);
    out
}

/// Reads one 4-byte BE length-prefixed OpenSSH agent message (`<= 1 MiB`) into a
/// zeroizing buffer. Returns `Ok(None)` on clean EOF at a frame boundary.
pub async fn read_ssh_agent_frame<R: AsyncRead + Unpin>(
    reader: &mut R,
) -> Result<Option<Zeroizing<Vec<u8>>>> {
    let mut len_buf = [0u8; 4];
    let mut read_so_far = 0usize;
    while read_so_far < 4 {
        let n = reader.read(&mut len_buf[read_so_far..]).await?;
        if n == 0 {
            if read_so_far == 0 {
                return Ok(None);
            }
            return Err(AgentError::Protocol(
                "unexpected EOF reading SSH agent frame length".into(),
            ));
        }
        read_so_far += n;
    }
    let len = u32::from_be_bytes(len_buf) as usize;
    if len == 0 || len > MAX_SSH_AGENT_FRAME_BYTES {
        return Err(AgentError::Protocol(format!(
            "SSH agent frame size {len} out of bounds (1..={MAX_SSH_AGENT_FRAME_BYTES})"
        )));
    }
    let mut buf = Zeroizing::new(vec![0u8; len]);
    reader.read_exact(buf.as_mut_slice()).await?;
    Ok(Some(buf))
}

/// Writes one 4-byte BE length-prefixed OpenSSH agent message (`<= 1 MiB`).
pub async fn write_ssh_agent_frame<W: AsyncWrite + Unpin>(
    writer: &mut W,
    body: &[u8],
) -> Result<()> {
    if body.is_empty() || body.len() > MAX_SSH_AGENT_FRAME_BYTES {
        return Err(AgentError::Protocol(format!(
            "SSH agent frame size {} out of bounds (1..={MAX_SSH_AGENT_FRAME_BYTES})",
            body.len()
        )));
    }
    let len = u32::try_from(body.len())
        .map_err(|_| AgentError::Protocol("SSH agent frame length overflow".into()))?;
    writer.write_all(&len.to_be_bytes()).await?;
    writer.write_all(body).await?;
    writer.flush().await?;
    Ok(())
}

/// Queries `SSH_AGENTC_REQUEST_IDENTITIES` directly over an OpenSSH `SSH_AUTH_SOCK`
/// Unix socket, returning `(public_blob, comment)` pairs.
pub async fn ssh_agent_request_identities(
    socket_path: impl AsRef<Path>,
) -> Result<Vec<(Vec<u8>, String)>> {
    #[cfg(unix)]
    {
        let (mut stream, _) =
            crate::ipc::connect_verified_unix_socket(socket_path.as_ref()).await?;
        write_ssh_agent_frame(&mut stream, &[SSH_AGENTC_REQUEST_IDENTITIES]).await?;
        let resp = read_ssh_agent_frame(&mut stream)
            .await?
            .ok_or_else(|| AgentError::Ipc("SSH agent closed connection".into()))?;
        parse_identities_answer(&resp)
    }
    #[cfg(not(unix))]
    {
        let _ = socket_path;
        Err(AgentError::Unsupported(
            "OpenSSH Unix domain socket client requires a Unix platform".into(),
        ))
    }
}

/// Sends `SSH_AGENTC_SIGN_REQUEST` directly over an OpenSSH `SSH_AUTH_SOCK`
/// Unix socket, returning the SSH signature wire blob.
pub async fn ssh_agent_sign_request(
    socket_path: impl AsRef<Path>,
    public_blob: &[u8],
    data: &[u8],
    flags: u32,
) -> Result<Vec<u8>> {
    #[cfg(unix)]
    {
        let (mut stream, _) =
            crate::ipc::connect_verified_unix_socket(socket_path.as_ref()).await?;
        let mut req = Vec::with_capacity(13 + public_blob.len() + data.len());
        req.push(SSH_AGENTC_SIGN_REQUEST);
        write_ssh_string(&mut req, public_blob);
        write_ssh_string(&mut req, data);
        req.extend_from_slice(&flags.to_be_bytes());
        write_ssh_agent_frame(&mut stream, &req).await?;
        let resp = read_ssh_agent_frame(&mut stream)
            .await?
            .ok_or_else(|| AgentError::Ipc("SSH agent closed connection".into()))?;
        parse_sign_response(&resp)
    }
    #[cfg(not(unix))]
    {
        let _ = (socket_path, public_blob, data, flags);
        Err(AgentError::Unsupported(
            "OpenSSH Unix domain socket client requires a Unix platform".into(),
        ))
    }
}

fn parse_identities_answer(frame: &[u8]) -> Result<Vec<(Vec<u8>, String)>> {
    let Some((&msg_type, mut cur)) = frame.split_first() else {
        return Err(AgentError::Protocol("empty SSH agent reply".into()));
    };
    if msg_type == SSH_AGENT_FAILURE {
        return Err(AgentError::Unauthorized(
            "SSH agent returned SSH_AGENT_FAILURE".into(),
        ));
    }
    if msg_type != SSH_AGENT_IDENTITIES_ANSWER {
        return Err(AgentError::Protocol(format!(
            "unexpected SSH agent message type {msg_type}"
        )));
    }
    let count = usize::try_from(read_u32(&mut cur)?)
        .map_err(|_| AgentError::Protocol("identity count overflow".into()))?;
    if count > MAX_IDENTITIES_ANSWER {
        return Err(AgentError::Protocol(
            "SSH agent returned too many identities".into(),
        ));
    }
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        let blob = read_ssh_string(&mut cur)?.to_vec();
        let comment = String::from_utf8_lossy(read_ssh_string(&mut cur)?).into_owned();
        out.push((blob, comment));
    }
    if !cur.is_empty() {
        return Err(AgentError::Protocol(
            "trailing bytes in SSH_AGENT_IDENTITIES_ANSWER".into(),
        ));
    }
    Ok(out)
}

fn parse_sign_response(frame: &[u8]) -> Result<Vec<u8>> {
    let Some((&msg_type, mut cur)) = frame.split_first() else {
        return Err(AgentError::Protocol("empty SSH agent reply".into()));
    };
    if msg_type == SSH_AGENT_FAILURE {
        return Err(AgentError::ActionDenied(
            "SSH agent refused signature request (SSH_AGENT_FAILURE)".into(),
        ));
    }
    if msg_type != SSH_AGENT_SIGN_RESPONSE {
        return Err(AgentError::Protocol(format!(
            "unexpected SSH agent message type {msg_type}"
        )));
    }
    let sig = read_ssh_string(&mut cur)?.to_vec();
    if !cur.is_empty() {
        return Err(AgentError::Protocol(
            "trailing bytes in SSH_AGENT_SIGN_RESPONSE".into(),
        ));
    }
    Ok(sig)
}

/// Converts a decrypted [`SshKeyEntry`] into its public [`SshIdentity`] and
/// validated [`SshPrivateKey`], verifying any optional `publicKey` field matches.
pub(crate) fn parse_ssh_key_entry(entry: &SshKeyEntry) -> Result<(SshIdentity, SshPrivateKey)> {
    let priv_key = SshPrivateKey::from_openssh_pem(&entry.private_key_pem)?;
    let mut comment = priv_key.comment().to_owned();
    if let Some(pub_field) = entry
        .public_key_field
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let (kt, blob, pub_comment) = parse_openssh_public_key(pub_field)?;
        if kt != priv_key.key_type() || blob != priv_key.ssh_public_blob() {
            return Err(AgentError::InvalidRequest(format!(
                "SSH item {:?} publicKey field does not match privateKey",
                entry.item_name
            )));
        }
        if comment.is_empty() && !pub_comment.is_empty() {
            comment = pub_comment;
        }
    }
    if comment.is_empty() {
        comment.clone_from(&entry.item_name);
    }
    let public_key = priv_key.public_key_line(Some(&comment))?;
    let identity = SshIdentity {
        vault: entry.vault.clone(),
        item_id: entry.item_id.clone(),
        item_name: entry.item_name.clone(),
        algorithm: priv_key.algorithm(),
        key_type: priv_key.key_type().to_owned(),
        comment,
        public_blob: priv_key.ssh_public_blob().to_vec(),
        public_key,
        fingerprint_sha256: priv_key.fingerprint_sha256(),
    };
    Ok((identity, priv_key))
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use dern_core::generate::{SshKeyOptions, generate_ssh_ed25519};
    use p256::ecdsa::signature::Verifier as _;
    use p256::ecdsa::{Signature as P256Signature, VerifyingKey as P256VerifyingKey};
    use proptest::prelude::*;
    use ring::signature::{
        ED25519, RSA_PKCS1_2048_8192_SHA256, RSA_PKCS1_2048_8192_SHA512, UnparsedPublicKey,
    };

    use super::*;

    fn test_ed25519_pem(comment: &str) -> (String, String, String) {
        let kp = generate_ssh_ed25519(&SshKeyOptions {
            comment: comment.to_owned(),
        })
        .unwrap();
        (
            kp.private_key_pem.as_str().to_owned(),
            kp.public_key.clone(),
            kp.fingerprint_sha256.clone(),
        )
    }

    fn encode_openssh_p256_pem(signing: &P256SigningKey, comment: &str) -> String {
        let q = signing.verifying_key().to_sec1_point(false);
        let q_bytes = q.as_bytes();
        let scalar = Zeroizing::new(signing.to_bytes());

        let mut pub_blob = Vec::new();
        write_ssh_string(&mut pub_blob, b"ecdsa-sha2-nistp256");
        write_ssh_string(&mut pub_blob, b"nistp256");
        write_ssh_string(&mut pub_blob, q_bytes);

        let mut priv_sec = Zeroizing::new(Vec::new());
        let checkint = [0x12u8, 0x34, 0x56, 0x78];
        priv_sec.extend_from_slice(&checkint);
        priv_sec.extend_from_slice(&checkint);
        write_ssh_string(&mut priv_sec, b"ecdsa-sha2-nistp256");
        write_ssh_string(&mut priv_sec, b"nistp256");
        write_ssh_string(&mut priv_sec, q_bytes);
        write_ssh_mpint(&mut priv_sec, scalar.as_slice());
        write_ssh_string(&mut priv_sec, comment.as_bytes());
        let mut pad = 1u8;
        while !priv_sec.len().is_multiple_of(8) {
            priv_sec.push(pad);
            pad = pad.wrapping_add(1);
        }

        let mut outer = Zeroizing::new(Vec::new());
        outer.extend_from_slice(OPENSSH_KEY_V1_MAGIC);
        write_ssh_string(&mut outer, b"none");
        write_ssh_string(&mut outer, b"none");
        write_ssh_string(&mut outer, b"");
        outer.extend_from_slice(&1u32.to_be_bytes());
        write_ssh_string(&mut outer, &pub_blob);
        write_ssh_string(&mut outer, &priv_sec);

        let b64 = Zeroizing::new(BASE64_STD.encode(&*outer));
        let mut pem = String::from("-----BEGIN OPENSSH PRIVATE KEY-----\n");
        for chunk in b64.as_bytes().chunks(70) {
            pem.push_str(std::str::from_utf8(chunk).unwrap());
            pem.push('\n');
        }
        pem.push_str("-----END OPENSSH PRIVATE KEY-----\n");
        pem
    }

    #[test]
    fn ed25519_openssh_pem_parses_signs_and_matches_core_fingerprint() {
        let (pem, pub_line, fp) = test_ed25519_pem("alice@dern");
        let parsed = SshPrivateKey::from_openssh_pem(&pem).unwrap();
        assert_eq!(parsed.algorithm(), SshKeyAlgorithm::Ed25519);
        assert_eq!(parsed.key_type(), "ssh-ed25519");
        assert_eq!(parsed.comment(), "alice@dern");
        assert_eq!(parsed.fingerprint_sha256(), fp);
        assert_eq!(parsed.public_key_line(None).unwrap(), pub_line);
        assert!(!format!("{parsed:?}").contains("BEGIN OPENSSH"));

        let msg = b"git commit payload";
        let sig_blob = parsed.sign_wire(msg, 0).unwrap();
        let mut cur = sig_blob.as_slice();
        assert_eq!(read_ssh_string(&mut cur).unwrap(), b"ssh-ed25519");
        let sig_raw = read_ssh_string(&mut cur).unwrap();
        assert_eq!(cur, b"");

        let mut pcur = parsed.ssh_public_blob();
        assert_eq!(read_ssh_string(&mut pcur).unwrap(), b"ssh-ed25519");
        let pk_raw = read_ssh_string(&mut pcur).unwrap();
        UnparsedPublicKey::new(&ED25519, pk_raw)
            .verify(msg, sig_raw)
            .unwrap();
    }

    #[test]
    fn ecdsa_p256_openssh_pem_parses_and_produces_canonical_mpint_signature() {
        let signing = P256SigningKey::from_slice(&[0x37u8; 32]).unwrap();
        let pem = encode_openssh_p256_pem(&signing, "ecdsa@dern");
        let parsed = SshPrivateKey::from_openssh_pem(&pem).unwrap();
        assert_eq!(parsed.algorithm(), SshKeyAlgorithm::EcdsaNistP256);
        assert_eq!(parsed.key_type(), "ecdsa-sha2-nistp256");

        let msg = b"ecdsa-ssh-test";
        let sig_blob = parsed.sign_wire(msg, 0).unwrap();
        let mut cur = sig_blob.as_slice();
        assert_eq!(read_ssh_string(&mut cur).unwrap(), b"ecdsa-sha2-nistp256");
        let mut inner = read_ssh_string(&mut cur).unwrap();
        assert_eq!(cur, b"");
        let r_mpint = read_ssh_string(&mut inner).unwrap();
        let s_mpint = read_ssh_string(&mut inner).unwrap();
        assert_eq!(inner, b"");

        let r_min = parse_positive_mpint(r_mpint, "r").unwrap();
        let s_min = parse_positive_mpint(s_mpint, "s").unwrap();
        let mut sig64 = [0u8; 64];
        sig64[32 - r_min.len()..32].copy_from_slice(&r_min);
        sig64[64 - s_min.len()..64].copy_from_slice(&s_min);
        let sig = P256Signature::from_slice(&sig64).unwrap();
        let vk = P256VerifyingKey::from(&signing);
        vk.verify(msg, &sig).unwrap();
    }

    fn encode_test_rsa_openssh_pem(comment: &str) -> (String, Vec<u8>, Vec<u8>) {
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
        fn der_tlv<'a>(cur: &mut &'a [u8], tag: u8) -> &'a [u8] {
            assert_eq!(cur[0], tag);
            let b = cur[1];
            let (len, hdr) = if b & 0x80 == 0 {
                (usize::from(b), 2)
            } else {
                let n = usize::from(b & 0x7f);
                let mut v = 0usize;
                for &x in &cur[2..2 + n] {
                    v = (v << 8) | usize::from(x);
                }
                (v, 2 + n)
            };
            let out = &cur[hdr..hdr + len];
            *cur = &cur[hdr + len..];
            out
        }
        let der = Zeroizing::new(BASE64_STD.decode(RSA_PKCS1_B64).unwrap());
        let mut seq = der_tlv(&mut der.as_slice(), 0x30);
        let _ver = der_tlv(&mut seq, 0x02);
        let modulus_n = der_tlv(&mut seq, 0x02);
        let pub_exp_e = der_tlv(&mut seq, 0x02);
        let priv_exp_d = der_tlv(&mut seq, 0x02);
        let prime_p = der_tlv(&mut seq, 0x02);
        let prime_q = der_tlv(&mut seq, 0x02);
        let _dp = der_tlv(&mut seq, 0x02);
        let _dq = der_tlv(&mut seq, 0x02);
        let iqmp = der_tlv(&mut seq, 0x02);

        let mut pub_blob = Vec::new();
        write_ssh_string(&mut pub_blob, b"ssh-rsa");
        write_ssh_mpint(&mut pub_blob, pub_exp_e);
        write_ssh_mpint(&mut pub_blob, modulus_n);

        let mut priv_sec = Zeroizing::new(Vec::new());
        let checkint = [0xaa, 0xbb, 0xcc, 0xdd];
        priv_sec.extend_from_slice(&checkint);
        priv_sec.extend_from_slice(&checkint);
        write_ssh_string(&mut priv_sec, b"ssh-rsa");
        write_ssh_mpint(&mut priv_sec, modulus_n);
        write_ssh_mpint(&mut priv_sec, pub_exp_e);
        write_ssh_mpint(&mut priv_sec, priv_exp_d);
        write_ssh_mpint(&mut priv_sec, iqmp);
        write_ssh_mpint(&mut priv_sec, prime_p);
        write_ssh_mpint(&mut priv_sec, prime_q);
        write_ssh_string(&mut priv_sec, comment.as_bytes());
        let mut pad = 1u8;
        while !priv_sec.len().is_multiple_of(8) {
            priv_sec.push(pad);
            pad = pad.wrapping_add(1);
        }

        let mut outer = Zeroizing::new(Vec::new());
        outer.extend_from_slice(OPENSSH_KEY_V1_MAGIC);
        write_ssh_string(&mut outer, b"none");
        write_ssh_string(&mut outer, b"none");
        write_ssh_string(&mut outer, b"");
        outer.extend_from_slice(&1u32.to_be_bytes());
        write_ssh_string(&mut outer, &pub_blob);
        write_ssh_string(&mut outer, &priv_sec);
        let b64 = Zeroizing::new(BASE64_STD.encode(&*outer));
        let mut pem = String::from("-----BEGIN OPENSSH PRIVATE KEY-----\n");
        for chunk in b64.as_bytes().chunks(70) {
            pem.push_str(std::str::from_utf8(chunk).unwrap());
            pem.push('\n');
        }
        pem.push_str("-----END OPENSSH PRIVATE KEY-----\n");
        (
            pem,
            modulus_n.iter().skip_while(|&&b| b == 0).copied().collect(),
            pub_exp_e.iter().skip_while(|&&b| b == 0).copied().collect(),
        )
    }

    #[test]
    fn rsa_openssh_pem_parses_and_signs_sha256_and_sha512_without_rsa_crate() {
        let (pem, modulus_n, pub_exp_e) = encode_test_rsa_openssh_pem("rsa@dern");
        let parsed = SshPrivateKey::from_openssh_pem(&pem).unwrap();
        assert_eq!(parsed.algorithm(), SshKeyAlgorithm::Rsa);
        assert_eq!(parsed.key_type(), "ssh-rsa");

        // Legacy SHA-1 (flags == 0) is cleanly refused.
        assert!(matches!(
            parsed.sign_wire(b"rsa-msg", 0),
            Err(AgentError::Unsupported(_))
        ));

        let msg = b"rsa-ssh-signing-payload";
        let sig256 = parsed.sign_wire(msg, SSH_AGENT_RSA_SHA2_256).unwrap();
        let mut c256 = sig256.as_slice();
        assert_eq!(read_ssh_string(&mut c256).unwrap(), b"rsa-sha2-256");
        let raw256 = read_ssh_string(&mut c256).unwrap();
        assert_eq!(c256, b"");

        let sig512 = parsed.sign_wire(msg, SSH_AGENT_RSA_SHA2_512).unwrap();
        let mut c512 = sig512.as_slice();
        assert_eq!(read_ssh_string(&mut c512).unwrap(), b"rsa-sha2-512");
        let raw512 = read_ssh_string(&mut c512).unwrap();
        assert_eq!(c512, b"");

        let pub_comps = PublicKeyComponents {
            n: modulus_n,
            e: pub_exp_e,
        };
        pub_comps
            .verify(&RSA_PKCS1_2048_8192_SHA256, msg, raw256)
            .unwrap();
        pub_comps
            .verify(&RSA_PKCS1_2048_8192_SHA512, msg, raw512)
            .unwrap();
    }

    #[test]
    fn sshsig_armor_round_trip_and_git_config_snippet() {
        let (pem, _, _) = test_ed25519_pem("git@dern");
        let parsed = SshPrivateKey::from_openssh_pem(&pem).unwrap();
        let payload = b"tree 0000\nauthor Alice <alice@example.com> 1700000000 +0000\n\ninit\n";

        for hash_alg in [SshSigHashAlgorithm::Sha256, SshSigHashAlgorithm::Sha512] {
            let armor = sign_sshsig_with_key(&parsed, "git", hash_alg, payload).unwrap();
            assert!(armor.starts_with(SSHSIG_BEGIN));
            assert!(armor.trim_end().ends_with(SSHSIG_END));
            let signed_data = build_sshsig_signed_data("git", hash_alg, payload).unwrap();
            assert_eq!(
                inspect_sshsig_namespace(&signed_data).as_deref(),
                Some("git")
            );

            let inner_b64: String = armor.lines().filter(|l| !l.starts_with("-----")).collect();
            let raw = BASE64_STD.decode(inner_b64).unwrap();
            assert!(raw.starts_with(SSHSIG_MAGIC));
            let ver = u32::from_be_bytes([raw[6], raw[7], raw[8], raw[9]]);
            assert_eq!(ver, 1);
            let mut cur = &raw[10..];
            assert_eq!(read_ssh_string(&mut cur).unwrap(), parsed.ssh_public_blob());
            assert_eq!(read_ssh_string(&mut cur).unwrap(), b"git");
            assert_eq!(read_ssh_string(&mut cur).unwrap(), b"");
            assert_eq!(
                read_ssh_string(&mut cur).unwrap(),
                hash_alg.as_str().as_bytes()
            );
            let sig_blob = read_ssh_string(&mut cur).unwrap();
            assert_eq!(cur, b"");
            let mut scur = sig_blob;
            assert_eq!(read_ssh_string(&mut scur).unwrap(), b"ssh-ed25519");
            let raw_sig = read_ssh_string(&mut scur).unwrap();
            let mut pcur = parsed.ssh_public_blob();
            let _ = read_ssh_string(&mut pcur).unwrap();
            let pk = read_ssh_string(&mut pcur).unwrap();
            UnparsedPublicKey::new(&ED25519, pk)
                .verify(&signed_data, raw_sig)
                .unwrap();
        }

        let id = SshIdentity {
            vault: "at:space/did:plc:test/personal".into(),
            item_id: "item-1".into(),
            item_name: "git-signing".into(),
            algorithm: SshKeyAlgorithm::Ed25519,
            key_type: "ssh-ed25519".into(),
            comment: "git@dern".into(),
            public_blob: parsed.ssh_public_blob().to_vec(),
            public_key: parsed.public_key_line(None).unwrap(),
            fingerprint_sha256: parsed.fingerprint_sha256(),
        };
        let snippet = git_ssh_sign_config_snippet(
            &id,
            Some(Path::new("/tmp/dern/ssh-agent.sock")),
            Some(Path::new("/tmp/dern/allowed_signers")),
        )
        .unwrap();
        assert!(snippet.contains("format = ssh"));
        assert!(snippet.contains("SSH_AUTH_SOCK='/tmp/dern/ssh-agent.sock'"));
        assert!(snippet.contains("allowedSignersFile = /tmp/dern/allowed_signers"));
    }

    #[tokio::test]
    async fn ssh_wire_framing_rejects_oversized_and_truncated_frames() {
        struct DummySshBackend;
        #[async_trait]
        impl SshAgentBackend for DummySshBackend {
            async fn list_identities(&self) -> Result<Vec<SshIdentity>> {
                Ok(Vec::new())
            }
            async fn sign_raw(
                &self,
                _public_blob: &[u8],
                _data: &[u8],
                _flags: u32,
                _peer: Option<&PeerIdentity>,
            ) -> Result<Vec<u8>> {
                Err(AgentError::Locked)
            }
        }

        let mut oversized = Vec::new();
        let bad_len = u32::try_from(MAX_SSH_AGENT_FRAME_BYTES + 1).unwrap();
        oversized.extend_from_slice(&bad_len.to_be_bytes());
        assert!(
            read_ssh_agent_frame(&mut Cursor::new(&oversized))
                .await
                .is_err()
        );

        let zero_len = [0u8; 4];
        assert!(
            read_ssh_agent_frame(&mut Cursor::new(&zero_len))
                .await
                .is_err()
        );

        let truncated = [0u8, 0u8, 0u8, 10u8, 11u8, 12u8];
        assert!(
            read_ssh_agent_frame(&mut Cursor::new(&truncated))
                .await
                .is_err()
        );

        assert!(
            read_ssh_agent_frame(&mut Cursor::new(&[]))
                .await
                .unwrap()
                .is_none()
        );

        let (mut client_io, server_io) = tokio::io::duplex(64);
        tokio::io::AsyncWriteExt::write_all(&mut client_io, &bad_len.to_be_bytes())
            .await
            .unwrap();
        let err = handle_ssh_agent_stream(server_io, None, &DummySshBackend, None)
            .await
            .unwrap_err();
        assert!(matches!(err, AgentError::Protocol(_)));
    }

    #[test]
    fn big_mod_matches_exact_modulus_arithmetic() {
        let p = [0x01, 0x00, 0x03]; // 65539
        let p_minus_1 = big_sub_one(&p).unwrap();
        assert_eq!(p_minus_1.as_slice(), &[0x01, 0x00, 0x02]); // 65538
        let d = [0x02, 0x00, 0x07]; // 131079 = 2*65538 + 3
        let rem = big_mod(&d, &p_minus_1).unwrap();
        assert_eq!(rem.as_slice(), &[3]);
    }

    proptest! {
        #[test]
        fn openssh_pem_parser_never_panics_on_arbitrary_input(s in ".*") {
            let _ = SshPrivateKey::from_openssh_pem(&s);
        }

        #[test]
        fn sshsig_inspector_never_panics_on_arbitrary_bytes(raw in proptest::collection::vec(any::<u8>(), 0..256)) {
            let _ = inspect_sshsig_namespace(&raw);
        }
    }
}
