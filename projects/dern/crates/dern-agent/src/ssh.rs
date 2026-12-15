//! `OpenSSH` private key parser (`openssh-key-v1`), signer, `SSH_AUTH_SOCK` wire
//! server (`draft-miller-ssh-agent`), and Git `gpg.format = ssh` (`SSHSIG`)
//! helpers backed by `RustCrypto` `ssh-key`.
//!
//! # Security model
//!
//! * Supported signing algorithms are post-quantum hybrid
//!   `ssh-mldsa44-ed25519`, `ssh-ed25519`, and `ecdsa-sha2-nistp256`. `RSA` SSH
//!   keys (`ssh-rsa`) are explicitly deferred under Dern's `no-rsa` policy.
//! * All private key material (decoded PEM buffers, `Ed25519` seeds, `P-256`
//!   scalars, and `ML-DSA-44` + `Ed25519` seeds) is held in zeroizing memory
//!   and wiped immediately on drop.
//! * `SSH_AGENTC_REQUEST_IDENTITIES (11)` exposes ONLY unlocked active vault
//!   `#SshKey` items and returns an empty list (`0` identities) when the daemon
//!   is locked.
//! * Every `SSH_AGENTC_SIGN_REQUEST (13)` and IPC SSH sign request is gated by
//!   an explicit [`SshSignPolicy`] hook (defaulting to [`crate::ApprovalHandler`]
//!   with [`crate::ActionKind::SshSign`]).
//! * The Unix domain socket listener reuses [`crate::ipc`] (`0o700` parent
//!   directory, `0o600` socket permissions, `.lock` advisory file lock, and
//!   `peer_cred` same-UID + process verification) and bounds all incoming frames
//!   to [`MAX_SSH_AGENT_FRAME_BYTES`] (1 MiB).

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STD;
use dern_core::encoding::sha256;
use p256::ecdsa::SigningKey as P256SigningKey;
use p256::ecdsa::signature::Signer as _;
use serde::{Deserialize, Serialize};
use ssh_key::encoding::{Decode as _, Decoder, Encode as _};
use ssh_key::{
    Algorithm, EcdsaCurve, Fingerprint, HashAlg, LineEnding, PrivateKey, PublicKey, Signature,
    SshSig,
};
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _};
use tokio::sync::{Mutex, watch};
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use crate::AgentClient;
use crate::error::{AgentError, Result};
use crate::ipc::{PeerIdentity, PeerPolicy};
use crate::protocol::ActionKind;
use crate::server::{ApprovalHandler, DefaultApprovalHandler};

/// Environment variable read by `OpenSSH` clients (`ssh`, `ssh-add`, `ssh-keygen`, `git`).
pub const SSH_AGENT_ENV: &str = "SSH_AUTH_SOCK";

/// Environment variable overriding Dern's default SSH agent socket path.
pub const DERN_SSH_AUTH_SOCK_ENV: &str = "DERN_SSH_AUTH_SOCK";

/// Maximum `OpenSSH` agent wire frame size (1 MiB).
pub const MAX_SSH_AGENT_FRAME_BYTES: usize = 1024 * 1024;

/// Maximum accepted PEM private key size (512 KiB).
const MAX_OPENSSH_PEM_BYTES: usize = 512 * 1024;

/// Maximum number of SSH identities answered in one `SSH_AGENT_IDENTITIES_ANSWER`.
const MAX_IDENTITIES_ANSWER: usize = 1024;

/// `OpenSSH` agent protocol generic failure (`SSH_AGENT_FAILURE`).
pub const SSH_AGENT_FAILURE: u8 = 5;

/// `OpenSSH` agent protocol generic success (`SSH_AGENT_SUCCESS`).
pub const SSH_AGENT_SUCCESS: u8 = 6;

/// `OpenSSH` agent request to list identities (`SSH_AGENTC_REQUEST_IDENTITIES`).
pub const SSH_AGENTC_REQUEST_IDENTITIES: u8 = 11;

/// `OpenSSH` agent response listing identities (`SSH_AGENT_IDENTITIES_ANSWER`).
pub const SSH_AGENT_IDENTITIES_ANSWER: u8 = 12;

/// `OpenSSH` agent request to sign data (`SSH_AGENTC_SIGN_REQUEST`).
pub const SSH_AGENTC_SIGN_REQUEST: u8 = 13;

/// `OpenSSH` agent signature response (`SSH_AGENT_SIGN_RESPONSE`).
pub const SSH_AGENT_SIGN_RESPONSE: u8 = 14;

/// `OpenSSH` agent extension request (`SSH_AGENTC_EXTENSION`).
pub const SSH_AGENTC_EXTENSION: u8 = 27;

/// Legacy wire flag requesting `rsa-sha2-256` (retained for wire compatibility).
pub const SSH_AGENT_RSA_SHA2_256: u32 = 0x02;

/// Legacy wire flag requesting `rsa-sha2-512` (retained for wire compatibility).
pub const SSH_AGENT_RSA_SHA2_512: u32 = 0x04;

const SSHSIG_MAGIC: &[u8] = b"SSHSIG";
pub(crate) const RSA_DEFERRED_MSG: &str =
    "RSA SSH keys are deferred under Dern's no-rsa policy; use ssh-mldsa44-ed25519 or ssh-ed25519";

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
    /// `ssh-mldsa44-ed25519` (post-quantum hybrid `ML-DSA-44` + `Ed25519`).
    Mldsa44Ed25519,
    /// `ssh-ed25519` (`Ed25519`).
    Ed25519,
    /// `ecdsa-sha2-nistp256` (`ECDSA` over NIST `P-256`).
    EcdsaNistP256,
    /// `ssh-rsa` (deferred under Dern's `no-rsa` policy; loading or signing
    /// returns [`AgentError::Unsupported`]).
    Rsa,
}

impl SshKeyAlgorithm {
    /// Canonical `OpenSSH` public key algorithm identifier.
    #[must_use]
    pub const fn ssh_name(self) -> &'static str {
        match self {
            Self::Mldsa44Ed25519 => "ssh-mldsa44-ed25519",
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

    const fn to_ssh_key(self) -> HashAlg {
        match self {
            Self::Sha256 => HashAlg::Sha256,
            Self::Sha512 => HashAlg::Sha512,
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
    /// Canonical key type string (`ssh-mldsa44-ed25519`, `ssh-ed25519`, `ecdsa-sha2-nistp256`).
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
    if let Ok(pk) = PublicKey::from_bytes(public_blob) {
        return pk.fingerprint(HashAlg::Sha256).to_string();
    }
    Fingerprint::Sha256(sha256(public_blob)).to_string()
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
    let mut pk = PublicKey::from_bytes(public_blob).map_err(|e| {
        AgentError::InvalidRequest(format!("invalid SSH public key wire blob: {e}"))
    })?;
    if pk.algorithm().as_str() != kt {
        return Err(AgentError::InvalidRequest(
            "SSH public key type does not match wire blob algorithm".into(),
        ));
    }
    pk.set_comment(clean_comment);
    pk.to_openssh()
        .map_err(|e| AgentError::InvalidRequest(format!("encoding SSH public key line: {e}")))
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
    let mut parts = trimmed.splitn(3, ' ');
    let key_type = parts
        .next()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AgentError::InvalidRequest("missing SSH public key type".into()))?;
    let rest_after_type = parts.next().unwrap_or_default().trim_start();
    let (blob_b64, comment_part) = if let Some((b64, rest)) = rest_after_type.split_once(' ') {
        (b64, rest.trim())
    } else {
        (rest_after_type, "")
    };
    if blob_b64.is_empty() {
        return Err(AgentError::InvalidRequest(
            "missing SSH public key payload".into(),
        ));
    }
    let normalized = if comment_part.is_empty() {
        format!("{key_type} {blob_b64}")
    } else {
        format!("{key_type} {blob_b64} {comment_part}")
    };
    let pk = PublicKey::from_openssh(&normalized)
        .map_err(|e| AgentError::InvalidRequest(format!("invalid OpenSSH public key: {e}")))?;
    let blob = pk
        .to_bytes()
        .map_err(|e| AgentError::InvalidRequest(format!("encoding SSH public key blob: {e}")))?;
    let comment_raw = pk
        .comment()
        .as_str()
        .map_err(|_| AgentError::InvalidRequest("SSH key comment is not valid UTF-8".into()))?;
    let comment = decode_comment_str(comment_raw)?;
    Ok((pk.algorithm().as_str().to_owned(), blob, comment))
}

/// Parsed unencrypted `openssh-key-v1` private key holding all secret material
/// in zeroizing memory via `ssh-key`.
pub struct SshPrivateKey {
    algorithm: SshKeyAlgorithm,
    public_blob: Vec<u8>,
    comment: String,
    inner: Option<PrivateKey>,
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
        self.inner = None;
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
    /// Parses an unencrypted `openssh-key-v1` PEM private key (`ssh-mldsa44-ed25519`,
    /// `ssh-ed25519`, or `ecdsa-sha2-nistp256`).
    pub fn from_openssh_pem(pem: &str) -> Result<Self> {
        let trimmed = Zeroizing::new(pem.trim().to_owned());
        if trimmed.is_empty() {
            return Err(AgentError::InvalidRequest(
                "empty OpenSSH private key PEM".into(),
            ));
        }
        if trimmed.len() > MAX_OPENSSH_PEM_BYTES {
            return Err(AgentError::InvalidRequest(
                "OpenSSH private key exceeds maximum size".into(),
            ));
        }

        let private_key = PrivateKey::from_openssh(trimmed.as_bytes()).map_err(|err| match err {
            ssh_key::Error::Encrypted => AgentError::Unsupported(
                "passphrase-encrypted OpenSSH private keys are not supported; store an unencrypted openssh-key-v1 PEM"
                    .into(),
            ),
            ssh_key::Error::AlgorithmUnsupported { algorithm } => {
                if matches!(algorithm, Algorithm::Rsa { .. }) {
                    AgentError::Unsupported(RSA_DEFERRED_MSG.into())
                } else {
                    AgentError::Unsupported(format!("unsupported OpenSSH key type {algorithm}"))
                }
            }
            other => AgentError::InvalidRequest(format!("invalid OpenSSH private key: {other}")),
        })?;

        if private_key.is_encrypted() {
            return Err(AgentError::Unsupported(
                "passphrase-encrypted OpenSSH private keys are not supported; store an unencrypted openssh-key-v1 PEM"
                    .into(),
            ));
        }

        let algorithm = match private_key.algorithm() {
            Algorithm::MlDsa44Ed25519 => SshKeyAlgorithm::Mldsa44Ed25519,
            Algorithm::Ed25519 => SshKeyAlgorithm::Ed25519,
            Algorithm::Ecdsa {
                curve: EcdsaCurve::NistP256,
            } => {
                let Some(ssh_key::private::EcdsaKeypair::NistP256 { public, private }) =
                    private_key.key_data().ecdsa()
                else {
                    return Err(AgentError::InvalidRequest(
                        "malformed NIST P-256 private key".into(),
                    ));
                };
                let signing = P256SigningKey::from_slice(private.as_slice())
                    .map_err(|_| AgentError::Crypto("invalid NIST P-256 private scalar".into()))?;
                if signing.verifying_key().to_sec1_point(false).as_bytes() != public.as_ref() {
                    return Err(AgentError::Crypto(
                        "P-256 public point does not match private scalar".into(),
                    ));
                }
                SshKeyAlgorithm::EcdsaNistP256
            }
            Algorithm::Rsa { .. } => {
                return Err(AgentError::Unsupported(RSA_DEFERRED_MSG.into()));
            }
            other => {
                return Err(AgentError::Unsupported(format!(
                    "unsupported OpenSSH key type {other}"
                )));
            }
        };

        let comment_raw = private_key
            .comment()
            .as_str()
            .map_err(|_| AgentError::InvalidRequest("SSH key comment is not valid UTF-8".into()))?;
        let comment = decode_comment_str(comment_raw)?;
        let public_blob = private_key.public_key().to_bytes().map_err(|e| {
            AgentError::InvalidRequest(format!("encoding SSH public key blob: {e}"))
        })?;

        Ok(Self {
            algorithm,
            public_blob,
            comment,
            inner: Some(private_key),
        })
    }

    fn inner_key(&self) -> Result<&PrivateKey> {
        self.inner.as_ref().ok_or(AgentError::Locked)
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
        if self.algorithm == SshKeyAlgorithm::Rsa {
            return Err(AgentError::Unsupported(RSA_DEFERRED_MSG.into()));
        }
        let key = self.inner_key()?;
        let signature = key
            .try_sign(data)
            .map_err(|e| AgentError::Crypto(format!("SSH signature generation failed: {e}")))?;
        signature
            .encode_vec()
            .map_err(|e| AgentError::Crypto(format!("encoding SSH signature blob: {e}")))
    }
}

fn decode_comment_str(raw: &str) -> Result<String> {
    if raw.chars().any(char::is_control) {
        return Err(AgentError::InvalidRequest(
            "SSH key comment must not contain control characters".into(),
        ));
    }
    Ok(raw.trim().to_owned())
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

/// Inspects an incoming `SSH_AGENTC_SIGN_REQUEST` payload to check whether it is
/// an `OpenSSH` `SSHSIG` preamble, returning the namespace (such as `"git"`).
#[must_use]
pub fn inspect_sshsig_namespace(data: &[u8]) -> Option<String> {
    let rest = data.strip_prefix(SSHSIG_MAGIC)?;
    let mut decoder = Decoder::from_bytes(rest).ok()?;
    let ns = String::decode(&mut decoder).ok()?;
    let reserved = Vec::<u8>::decode(&mut decoder).ok()?;
    let hash_alg = HashAlg::decode(&mut decoder).ok()?;
    let digest = Vec::<u8>::decode(&mut decoder).ok()?;
    if !decoder.is_finished() || !reserved.is_empty() {
        return None;
    }
    if digest.len() != hash_alg.digest_size() {
        return None;
    }
    if ns.is_empty() || ns.chars().any(char::is_control) {
        return None;
    }
    Some(ns)
}

/// Builds the exact byte buffer signed by an SSH key when creating an `SSHSIG`
/// v1 signature (`"SSHSIG" || string namespace || string "" || string hash_alg || string H(payload)`).
pub fn build_sshsig_signed_data(
    namespace: &str,
    hash_alg: SshSigHashAlgorithm,
    payload: &[u8],
) -> Result<Vec<u8>> {
    validate_sshsig_namespace(namespace)?;
    SshSig::signed_data(namespace, hash_alg.to_ssh_key(), payload)
        .map_err(|e| AgentError::InvalidRequest(format!("building SSHSIG signed data: {e}")))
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
    let public_key = PublicKey::from_bytes(public_blob).map_err(|e| {
        AgentError::InvalidRequest(format!("invalid public key blob for SSHSIG: {e}"))
    })?;
    let signature = Signature::try_from(signature_blob).map_err(|e| {
        AgentError::InvalidRequest(format!("invalid signature blob for SSHSIG: {e}"))
    })?;
    if public_key.algorithm().is_rsa() || signature.algorithm().is_rsa() {
        return Err(AgentError::Unsupported(RSA_DEFERRED_MSG.into()));
    }
    let sshsig = SshSig::new(
        public_key.into(),
        namespace,
        hash_alg.to_ssh_key(),
        signature,
    )
    .map_err(|e| AgentError::InvalidRequest(format!("building SSHSIG envelope: {e}")))?;
    sshsig
        .to_pem(LineEnding::LF)
        .map_err(|e| AgentError::Crypto(format!("encoding SSHSIG PEM armor: {e}")))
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
    validate_sshsig_namespace(namespace)?;
    if key.algorithm() == SshKeyAlgorithm::Rsa {
        return Err(AgentError::Unsupported(RSA_DEFERRED_MSG.into()));
    }
    let sshsig = SshSig::sign(key.inner_key()?, namespace, hash_alg.to_ssh_key(), payload)
        .map_err(|e| AgentError::Crypto(format!("signing SSHSIG payload: {e}")))?;
    sshsig
        .to_pem(LineEnding::LF)
        .map_err(|e| AgentError::Crypto(format!("encoding SSHSIG PEM armor: {e}")))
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
    /// Peer process the OS verified on `SSH_AUTH_SOCK` or the agent IPC
    /// socket, if available. For a relayed request this is the relay.
    pub peer: Option<PeerIdentity>,
    /// Process a trusted relay (the standalone SSH agent proxy, running the
    /// agent's own executable) says it asks on behalf of. The OS did not
    /// verify it: only the relay in `peer` vouches for it.
    pub forwarded_requester: Option<PeerIdentity>,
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
        // The verified peer comes first, so a forwarded requester cannot
        // push it out of view; the forwarded one is marked as unverified.
        let peer_desc = req
            .peer
            .as_ref()
            .and_then(describe_peer)
            .map(|desc| format!(" for {desc}"));
        let forwarded_desc = req.forwarded_requester.as_ref().map(|requester| {
            format!(
                " on behalf of {} (unverified, reported by the relay)",
                describe_peer(requester).unwrap_or_else(|| "an unknown process".into())
            )
        });
        let summary = format!(
            "Sign {scope} with {} key {:?} ({}){}{}",
            req.key_type,
            req.item_name,
            req.fingerprint_sha256,
            peer_desc.unwrap_or_default(),
            forwarded_desc.unwrap_or_default()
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

/// Describes a peer process for an approval prompt.
fn describe_peer(peer: &PeerIdentity) -> Option<String> {
    let exe = peer
        .executable
        .as_ref()
        .map(|path| path.display().to_string())
        .or_else(|| peer.process_name.clone());
    match (exe, peer.pid) {
        (Some(e), Some(pid)) => Some(format!("{e} (pid {pid})")),
        (Some(e), None) => Some(e),
        (None, Some(pid)) => Some(format!("pid {pid}")),
        (None, None) => None,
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
        peer: Option<&PeerIdentity>,
    ) -> Result<Vec<u8>> {
        // Forward the real requester: the agent sees only this proxy, so
        // without it the agent's peer policy and approval prompt would judge
        // the proxy instead of the process that asked.
        let selector = BASE64_STD.encode(public_blob);
        let mut guard = self.client.lock().await;
        if let Some(c) = guard.as_mut() {
            match c.sign_with_key_for(&selector, data, flags, peer).await {
                Ok(sig) => return Ok(sig),
                Err(AgentError::Ipc(_) | AgentError::Io(_)) => {
                    *guard = None;
                }
                Err(e) => return Err(e),
            }
        }
        let mut fresh = AgentClient::connect(&self.ipc_socket_path).await?;
        let sig = fresh
            .sign_with_key_for(&selector, data, flags, peer)
            .await?;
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
                forwarded_requester: None,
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
            SshKeyAlgorithm::Rsa => return Err(AgentError::Unsupported(RSA_DEFERRED_MSG.into())),
            SshKeyAlgorithm::Mldsa44Ed25519
            | SshKeyAlgorithm::Ed25519
            | SshKeyAlgorithm::EcdsaNistP256 => 0,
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
                    forwarded_requester: None,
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

    use dern_core::generate::{SshKeyOptions, generate_ssh_ed25519, generate_ssh_mldsa44_ed25519};
    use p256::ecdsa::signature::Verifier as _;
    use p256::ecdsa::{Signature as P256Signature, VerifyingKey as P256VerifyingKey};
    use proptest::prelude::*;
    use ssh_key::Mpint;
    use ssh_key::private::{
        EcdsaKeypair, EcdsaPrivateKey, KeypairData, MlDsa44Ed25519Keypair, RsaKeypair,
        RsaPrivateKey,
    };
    use ssh_key::public::RsaPublicKey;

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
        let mut scalar_bytes = Zeroizing::new([0u8; 32]);
        scalar_bytes.copy_from_slice(&signing.to_bytes());
        let keypair = EcdsaKeypair::NistP256 {
            public: (*q.as_bytes()).try_into().unwrap(),
            private: EcdsaPrivateKey::from(*scalar_bytes),
        };
        PrivateKey::new(KeypairData::Ecdsa(keypair), comment)
            .unwrap()
            .to_openssh(LineEnding::LF)
            .unwrap()
            .as_str()
            .to_owned()
    }

    fn encode_openssh_mldsa44_ed25519_pem(seed: [u8; 64], comment: &str) -> String {
        let kp = MlDsa44Ed25519Keypair::from_seed(&seed).unwrap();
        PrivateKey::new(KeypairData::MlDsa44Ed25519(kp), comment)
            .unwrap()
            .to_openssh(LineEnding::LF)
            .unwrap()
            .as_str()
            .to_owned()
    }

    fn encode_test_rsa_openssh_pem(comment: &str) -> String {
        // Minimal structural RSA keypair fixture for verifying explicit deferral on load.
        let modulus_n = Mpint::from_bytes(&[0x01, 0x00, 0x01]).unwrap();
        let exponent_e = Mpint::from_bytes(&[0x01, 0x00, 0x01]).unwrap();
        let priv_d = Mpint::from_bytes(&[0x03]).unwrap();
        let iqmp = Mpint::from_bytes(&[0x05]).unwrap();
        let prime_p = Mpint::from_bytes(&[0x07]).unwrap();
        let prime_q = Mpint::from_bytes(&[0x0b]).unwrap();
        let pub_rsa = RsaPublicKey::new(exponent_e, modulus_n).unwrap();
        let priv_rsa = RsaPrivateKey::new(priv_d, iqmp, prime_p, prime_q).unwrap();
        let kp = RsaKeypair::new(pub_rsa, priv_rsa).unwrap();
        PrivateKey::new(KeypairData::Rsa(kp), comment)
            .unwrap()
            .to_openssh(LineEnding::LF)
            .unwrap()
            .as_str()
            .to_owned()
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
        let sig = Signature::try_from(sig_blob.as_slice()).unwrap();
        assert_eq!(sig.algorithm(), Algorithm::Ed25519);

        let pk = PublicKey::from_bytes(parsed.ssh_public_blob()).unwrap();
        pk.key_data().verify(msg, &sig).unwrap();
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
        let sig = Signature::try_from(sig_blob.as_slice()).unwrap();
        assert_eq!(
            sig.algorithm(),
            Algorithm::Ecdsa {
                curve: EcdsaCurve::NistP256
            }
        );

        let pk = PublicKey::from_bytes(parsed.ssh_public_blob()).unwrap();
        pk.key_data().verify(msg, &sig).unwrap();

        let p256_sig = P256Signature::try_from(&sig).unwrap();
        let vk = P256VerifyingKey::from(&signing);
        vk.verify(msg, &p256_sig).unwrap();
    }

    #[test]
    fn mldsa44_ed25519_openssh_pem_parses_signs_and_verifies_sshsig() {
        let pem = encode_openssh_mldsa44_ed25519_pem([0x29u8; 64], "pqc@dern");
        let parsed = SshPrivateKey::from_openssh_pem(&pem).unwrap();
        assert_eq!(parsed.algorithm(), SshKeyAlgorithm::Mldsa44Ed25519);
        assert_eq!(parsed.key_type(), "ssh-mldsa44-ed25519");
        assert_eq!(parsed.comment(), "pqc@dern");

        let pub_line = parsed.public_key_line(None).unwrap();
        assert!(pub_line.starts_with("ssh-mldsa44-ed25519 "));
        let pk = PublicKey::from_openssh(&pub_line).unwrap();
        assert_eq!(
            pk.fingerprint(HashAlg::Sha256).to_string(),
            parsed.fingerprint_sha256()
        );

        let msg = b"post-quantum ssh wire challenge";
        let sig_blob = parsed.sign_wire(msg, 0).unwrap();
        let sig = Signature::try_from(sig_blob.as_slice()).unwrap();
        assert_eq!(sig.algorithm(), Algorithm::MlDsa44Ed25519);
        pk.key_data().verify(msg, &sig).unwrap();
        assert!(pk.key_data().verify(b"tampered", &sig).is_err());

        for hash_alg in [SshSigHashAlgorithm::Sha256, SshSigHashAlgorithm::Sha512] {
            let armor = sign_sshsig_with_key(&parsed, "git", hash_alg, msg).unwrap();
            let sshsig = SshSig::from_pem(&armor).unwrap();
            assert_eq!(sshsig.algorithm(), Algorithm::MlDsa44Ed25519);
            pk.verify("git", msg, &sshsig).unwrap();
        }
    }

    /// A key from the generator the apps use (`dern_core::generate`) loads
    /// in the agent with the public key and fingerprint the generator
    /// reported, and signs.
    #[test]
    fn generated_mldsa44_ed25519_keys_load_and_sign_in_the_agent() {
        let generated = generate_ssh_mldsa44_ed25519(&SshKeyOptions {
            comment: "phone@dern".into(),
        })
        .unwrap();
        let parsed = SshPrivateKey::from_openssh_pem(&generated.private_key_pem).unwrap();
        assert_eq!(parsed.algorithm(), SshKeyAlgorithm::Mldsa44Ed25519);
        assert_eq!(parsed.public_key_line(None).unwrap(), generated.public_key);
        assert_eq!(parsed.fingerprint_sha256(), generated.fingerprint_sha256);

        let pk = PublicKey::from_openssh(&generated.public_key).unwrap();
        let msg = b"agent challenge";
        let sig = Signature::try_from(parsed.sign_wire(msg, 0).unwrap().as_slice()).unwrap();
        pk.key_data().verify(msg, &sig).unwrap();
    }

    #[test]
    fn rsa_openssh_pem_is_explicitly_rejected_under_no_rsa_policy() {
        let pem = encode_test_rsa_openssh_pem("rsa@dern");
        let err = SshPrivateKey::from_openssh_pem(&pem).unwrap_err();
        assert!(
            matches!(err, AgentError::Unsupported(ref msg) if msg.contains("no-rsa")),
            "expected explicit RSA deferral error, got {err:?}"
        );
    }

    #[test]
    fn sshsig_armor_round_trip_and_git_config_snippet() {
        let (pem, _, _) = test_ed25519_pem("git@dern");
        let parsed = SshPrivateKey::from_openssh_pem(&pem).unwrap();
        let payload = b"tree 0000\nauthor Alice <alice@example.com> 1700000000 +0000\n\ninit\n";
        let pk = PublicKey::from_bytes(parsed.ssh_public_blob()).unwrap();

        for hash_alg in [SshSigHashAlgorithm::Sha256, SshSigHashAlgorithm::Sha512] {
            let armor = sign_sshsig_with_key(&parsed, "git", hash_alg, payload).unwrap();
            assert!(armor.starts_with("-----BEGIN SSH SIGNATURE-----"));
            assert!(armor.trim_end().ends_with("-----END SSH SIGNATURE-----"));
            let signed_data = build_sshsig_signed_data("git", hash_alg, payload).unwrap();
            assert_eq!(
                inspect_sshsig_namespace(&signed_data).as_deref(),
                Some("git")
            );
            let sshsig = SshSig::from_pem(&armor).unwrap();
            assert_eq!(sshsig.namespace(), "git");
            pk.verify("git", payload, &sshsig).unwrap();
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
