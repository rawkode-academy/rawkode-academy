//! Chrome/Firefox Native Messaging framing, extension-origin validation, and
//! post-quantum E2E-encrypted Native Messaging channel (`NmhChannel`).
//!
//! # Security model
//!
//! A browser Native Messaging host (`dern-nmh`) communicates with the browser
//! over stdin/stdout using 4-byte little-endian length-prefixed JSON frames
//! bounded to 1 MiB (`MAX_NMH_FRAME_BYTES`). To ensure rogue local processes
//! inspecting stdio or extension storage cannot read secrets:
//!
//! 1. The browser extension and `dern-agent` establish an ephemeral **X-Wing**
//!    (`ML-KEM-768` + `X25519`) session key bound to the validated extension
//!    origin and both nonces.
//! 2. The browser commits to its nonce in `Hello` and reveals it only after
//!    the agent has sent its nonce and sealed session secret, so neither side
//!    can choose its values after seeing the other's. The channel keys and the
//!    SAS code are derived from a hash of the whole handshake transcript,
//!    including the browser's X-Wing public key and the KEM ciphertext. A
//!    relay in the middle that swaps the key ends up with a different
//!    transcript on each side, so the two codes match only by chance (one in
//!    a million), and it cannot search for a match because the nonce that
//!    fixes both codes is revealed after both transcripts are fixed.
//! 3. Both endpoints derive a matching **6-digit SAS pairing code**. Until the
//!    user confirms the pairing on `dern-agent`, secret requests fail closed
//!    with [`AgentError::PairingRequired`].
//! 4. All subsequent [`AgentRequest`] / [`AgentResponse`] frames are encrypted
//!    end-to-end with `XChaCha20-Poly1305` using directional keys and strict
//!    monotonic sequence numbers bound into AEAD associated data.

use std::collections::BTreeSet;
use std::io::{Read, Write};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STD;
use dern_core::crypto::{KemKey, KemPublicKey, Opener as _, Sealed, SymmetricKey, random};
use dern_core::encoding::{Bytes, Transcript, hex};
use hkdf::Hkdf;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest as _, Sha256};
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _};
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use crate::error::{AgentError, Result};
use crate::protocol::{AgentRequest, AgentResponse, NmhWireMessage};

/// Native Messaging maximum frame length (1 MiB, per Chrome/Firefox spec).
pub const MAX_NMH_FRAME_BYTES: usize = 1024 * 1024;

/// Environment variable supplying additional allowed extension origins/IDs
/// (comma-separated).
pub const NMH_ALLOWED_ORIGINS_ENV: &str = "DERN_NMH_ALLOWED_ORIGINS";

/// Compiled default Dern browser extension IDs / origins.
pub const DEFAULT_ALLOWED_ORIGINS: &[&str] = &[
    // Official Dern Firefox extension ID.
    "dern@rawkode.academy",
    // The Chromium build, whose manifest key pins this ID (see
    // apps/extension/scripts/build.mjs). The key is public, so the ID only
    // routes: SAS pairing is what admits an extension.
    "chrome-extension://lknjbncofofgcgdcdkaenhcpljimjhoa/",
];

const NMH_PROTOCOL_VERSION: u16 = 2;
const MAX_SAS_FAILURES: u8 = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Direction {
    ClientToServer,
    ServerToClient,
}

impl Direction {
    const fn tag(self) -> &'static str {
        match self {
            Self::ClientToServer => "c2s",
            Self::ServerToClient => "s2c",
        }
    }
}

/// Writes one 4-byte little-endian length-prefixed JSON frame (bounded to 1 MiB)
/// to a synchronous writer (such as `std::io::stdout()`).
pub fn write_nmh_frame_sync<W: Write, T: Serialize>(writer: &mut W, msg: &T) -> Result<()> {
    let payload = Zeroizing::new(serde_json::to_vec(msg)?);
    if payload.is_empty() || payload.len() > MAX_NMH_FRAME_BYTES {
        return Err(AgentError::Protocol(format!(
            "NMH frame size {} out of bounds (1..={MAX_NMH_FRAME_BYTES})",
            payload.len()
        )));
    }
    let len = u32::try_from(payload.len())
        .map_err(|_| AgentError::Protocol("NMH frame length overflow".into()))?;
    writer.write_all(&len.to_le_bytes())?;
    writer.write_all(&payload)?;
    writer.flush()?;
    Ok(())
}

/// Reads one 4-byte little-endian length-prefixed JSON frame (bounded to 1 MiB)
/// from a synchronous reader (such as `std::io::stdin()`). Returns `Ok(None)`
/// on clean EOF at a frame boundary.
pub fn read_nmh_frame_sync<R: Read, T: DeserializeOwned>(reader: &mut R) -> Result<Option<T>> {
    let mut len_buf = [0u8; 4];
    let mut read_so_far = 0usize;
    while read_so_far < 4 {
        let n = reader.read(&mut len_buf[read_so_far..])?;
        if n == 0 {
            if read_so_far == 0 {
                return Ok(None);
            }
            return Err(AgentError::Protocol(
                "unexpected EOF reading NMH frame length".into(),
            ));
        }
        read_so_far += n;
    }
    let len = u32::from_le_bytes(len_buf) as usize;
    if len == 0 || len > MAX_NMH_FRAME_BYTES {
        return Err(AgentError::Protocol(format!(
            "NMH frame size {len} exceeds maximum {MAX_NMH_FRAME_BYTES}"
        )));
    }
    let mut buf = Zeroizing::new(vec![0u8; len]);
    reader.read_exact(buf.as_mut_slice())?;
    let val = serde_json::from_slice(&buf)?;
    Ok(Some(val))
}

/// Async version of [`write_nmh_frame_sync`].
pub async fn write_nmh_frame<W, T>(writer: &mut W, msg: &T) -> Result<()>
where
    W: AsyncWrite + Unpin,
    T: Serialize,
{
    let payload = Zeroizing::new(serde_json::to_vec(msg)?);
    if payload.is_empty() || payload.len() > MAX_NMH_FRAME_BYTES {
        return Err(AgentError::Protocol(format!(
            "NMH frame size {} out of bounds (1..={MAX_NMH_FRAME_BYTES})",
            payload.len()
        )));
    }
    let len = u32::try_from(payload.len())
        .map_err(|_| AgentError::Protocol("NMH frame length overflow".into()))?;
    writer.write_all(&len.to_le_bytes()).await?;
    writer.write_all(&payload).await?;
    writer.flush().await?;
    Ok(())
}

/// Async version of [`read_nmh_frame_sync`].
pub async fn read_nmh_frame<R, T>(reader: &mut R) -> Result<Option<T>>
where
    R: AsyncRead + Unpin,
    T: DeserializeOwned,
{
    let mut len_buf = [0u8; 4];
    let mut read_so_far = 0usize;
    while read_so_far < 4 {
        let n = reader.read(&mut len_buf[read_so_far..]).await?;
        if n == 0 {
            if read_so_far == 0 {
                return Ok(None);
            }
            return Err(AgentError::Protocol(
                "unexpected EOF reading NMH frame length".into(),
            ));
        }
        read_so_far += n;
    }
    let len = u32::from_le_bytes(len_buf) as usize;
    if len == 0 || len > MAX_NMH_FRAME_BYTES {
        return Err(AgentError::Protocol(format!(
            "NMH frame size {len} exceeds maximum {MAX_NMH_FRAME_BYTES}"
        )));
    }
    let mut buf = Zeroizing::new(vec![0u8; len]);
    reader.read_exact(buf.as_mut_slice()).await?;
    let val = serde_json::from_slice(&buf)?;
    Ok(Some(val))
}

/// Allowlist of verified browser extension origins or Firefox extension IDs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionAllowlist {
    origins: BTreeSet<String>,
}

impl Default for ExtensionAllowlist {
    fn default() -> Self {
        Self::from_env_and_defaults()
    }
}

impl ExtensionAllowlist {
    /// Creates an allowlist from explicit validated extension origins/IDs.
    pub fn new(origins: impl IntoIterator<Item = impl Into<String>>) -> Result<Self> {
        let mut set = BTreeSet::new();
        for raw in origins {
            let norm = normalize_extension_origin(&raw.into())?;
            set.insert(norm);
        }
        Ok(Self { origins: set })
    }

    /// Loads compiled defaults merged with `DERN_NMH_ALLOWED_ORIGINS`.
    #[must_use]
    pub fn from_env_and_defaults() -> Self {
        let mut set = BTreeSet::new();
        for &d in DEFAULT_ALLOWED_ORIGINS {
            if let Ok(norm) = normalize_extension_origin(d) {
                set.insert(norm);
            }
        }
        if let Ok(raw) = std::env::var(NMH_ALLOWED_ORIGINS_ENV) {
            for item in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                if let Ok(norm) = normalize_extension_origin(item) {
                    set.insert(norm);
                }
            }
        }
        Self { origins: set }
    }

    /// Returns whether `origin` is a syntactically valid extension origin/ID
    /// present in this allowlist.
    #[must_use]
    pub fn contains(&self, origin: &str) -> bool {
        normalize_extension_origin(origin).is_ok_and(|norm| self.origins.contains(&norm))
    }

    /// Returns all normalized entries in the allowlist.
    #[must_use]
    pub fn entries(&self) -> &BTreeSet<String> {
        &self.origins
    }
}

/// Normalizes and validates a Chrome (`chrome-extension://...`) or Firefox
/// (`moz-extension://...` or add-on ID) caller origin.
pub fn normalize_extension_origin(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed == "*"
        || trimmed.contains('*')
        || trimmed.chars().any(char::is_control)
    {
        return Err(AgentError::Unauthorized(
            "malformed or wildcard extension origin".into(),
        ));
    }
    if let Some(rest) = trimmed.strip_prefix("chrome-extension://") {
        let id = rest.strip_suffix('/').unwrap_or(rest);
        if id.len() != 32 || !id.bytes().all(|b| matches!(b, b'a'..=b'p')) {
            return Err(AgentError::Unauthorized(format!(
                "invalid Chrome extension ID in origin {trimmed:?}"
            )));
        }
        return Ok(format!("chrome-extension://{id}/"));
    }
    if let Some(rest) = trimmed.strip_prefix("moz-extension://") {
        let uuid = rest.strip_suffix('/').unwrap_or(rest);
        if !is_valid_uuid(uuid) {
            return Err(AgentError::Unauthorized(format!(
                "invalid Firefox extension UUID in origin {trimmed:?}"
            )));
        }
        return Ok(format!("moz-extension://{}/", uuid.to_ascii_lowercase()));
    }
    // Firefox Native Messaging passes extension ID as `name@domain` or `{uuid}`.
    if trimmed.starts_with('{') && trimmed.ends_with('}') {
        let inner = &trimmed[1..trimmed.len() - 1];
        if is_valid_uuid(inner) {
            return Ok(format!("{{{}}}", inner.to_ascii_lowercase()));
        }
        return Err(AgentError::Unauthorized(format!(
            "invalid Firefox brace UUID extension ID {trimmed:?}"
        )));
    }
    if let Some((local, domain)) = trimmed.split_once('@')
        && !local.is_empty()
        && !domain.is_empty()
        && domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && local
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
        && domain
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
    {
        return Ok(trimmed.to_ascii_lowercase());
    }
    Err(AgentError::Unauthorized(format!(
        "unsupported Native Messaging caller origin {trimmed:?}"
    )))
}

fn is_valid_uuid(s: &str) -> bool {
    let bytes = s.as_bytes();
    if bytes.len() != 36 {
        return false;
    }
    for (i, b) in bytes.iter().enumerate() {
        if matches!(i, 8 | 13 | 18 | 23) {
            if *b != b'-' {
                return false;
            }
        } else if !b.is_ascii_hexdigit() {
            return false;
        }
    }
    true
}

/// Validates `origin` against `allowlist` and returns the canonical origin.
pub fn validate_extension_origin(origin: &str, allowlist: &ExtensionAllowlist) -> Result<String> {
    let norm = normalize_extension_origin(origin)?;
    if !allowlist.origins.contains(&norm) {
        return Err(AgentError::Unauthorized(format!(
            "extension origin {norm:?} is not in allowlist"
        )));
    }
    Ok(norm)
}

/// Extracts and validates the browser extension caller origin from process
/// arguments (`argv[1..]` per Chrome/Firefox Native Messaging conventions).
///
/// * Chrome passes `chrome-extension://<id>/` as `argv[1]`.
/// * Firefox passes `<manifest_path>` as `argv[1]` and `<extension_id>` as `argv[2]`.
pub fn resolve_caller_origin_from_args(
    args: &[String],
    allowlist: &ExtensionAllowlist,
) -> Result<String> {
    if let Some(arg2) = args.get(2)
        && let Ok(valid) = validate_extension_origin(arg2, allowlist)
    {
        return Ok(valid);
    }
    if let Some(arg1) = args.get(1)
        && let Ok(valid) = validate_extension_origin(arg1, allowlist)
    {
        return Ok(valid);
    }
    Err(AgentError::Unauthorized(
        "Native Messaging caller origin missing or not allowlisted".into(),
    ))
}

#[derive(Serialize, Deserialize, Zeroize, ZeroizeOnDrop)]
struct KemSessionPayload {
    session_secret_b64: String,
    server_nonce_b64: String,
}

struct DerivedChannelKeys {
    c2s: SymmetricKey,
    s2c: SymmetricKey,
    sas_code: Zeroizing<String>,
}

impl Drop for DerivedChannelKeys {
    fn drop(&mut self) {
        self.c2s.zeroize();
        self.s2c.zeroize();
    }
}

fn handshake_aad(
    version: u16,
    origin: &str,
    session_id: &str,
    client_nonce_commitment: &[u8; 32],
    server_nonce: &[u8; 32],
) -> Transcript {
    let mut t = Transcript::new("dern/v2/nmh-handshake-aad");
    t.append_u64("version", u64::from(version))
        .append_str("origin", origin)
        .append_str("session_id", session_id)
        .append("client_nonce_commitment", client_nonce_commitment)
        .append("server_nonce", server_nonce);
    t
}

/// SHA-256 commitment to the client nonce, sent in `Hello` before the agent
/// picks its own values.
fn client_nonce_commitment(client_nonce: &[u8; 32]) -> [u8; 32] {
    let mut t = Transcript::new("dern/v2/nmh-client-nonce-commitment");
    t.append("client_nonce", client_nonce);
    Sha256::digest(t.as_bytes()).into()
}

/// Fields of `Hello` and `ServerHello` that the channel keys and SAS code are
/// bound to. Each side builds it from the values it sent and received, so a
/// relay that changes any of them leaves the two sides with different keys and
/// different codes.
struct HandshakeTranscript<'a> {
    version: u16,
    origin: &'a str,
    client_nonce_commitment: &'a [u8; 32],
    client_kem_public_key: &'a [u8],
    session_id: &'a str,
    server_nonce: &'a [u8; 32],
    kem_encapsulation: &'a [u8],
    kem_ciphertext: &'a [u8],
    pairing_required: bool,
}

impl HandshakeTranscript<'_> {
    /// SHA-256 hash of the transcript.
    fn hash(&self) -> [u8; 32] {
        let mut t = Transcript::new("dern/v2/nmh-handshake-transcript");
        t.append_u64("version", u64::from(self.version))
            .append_str("origin", self.origin)
            .append("client_nonce_commitment", self.client_nonce_commitment)
            .append("client_kem_pub", self.client_kem_public_key)
            .append_str("session_id", self.session_id)
            .append("server_nonce", self.server_nonce)
            .append("kem_enc", self.kem_encapsulation)
            .append("kem_ct", self.kem_ciphertext)
            .append_u64("pairing_required", u64::from(self.pairing_required));
        Sha256::digest(t.as_bytes()).into()
    }
}

fn constant_time_equal(a: &[u8], b: &[u8]) -> bool {
    let mut diff = u8::from(a.len() != b.len());
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn derive_channel_keys(
    session_secret: &[u8; 32],
    client_nonce: &[u8; 32],
    transcript_hash: &[u8; 32],
) -> DerivedChannelKeys {
    let mut salt = Zeroizing::new([0u8; 64]);
    salt[..32].copy_from_slice(client_nonce);
    salt[32..].copy_from_slice(transcript_hash);
    let hk = Hkdf::<Sha256>::new(Some(&*salt), session_secret);

    let expand = |label: &str, out: &mut [u8]| {
        let mut info = Transcript::new(label);
        info.append("transcript", transcript_hash);
        hk.expand(info.as_bytes(), out).expect("valid HKDF length");
    };

    let mut c2s = Zeroizing::new([0u8; 32]);
    expand("dern/v2/nmh-c2s", c2s.as_mut());
    let mut s2c = Zeroizing::new([0u8; 32]);
    expand("dern/v2/nmh-s2c", s2c.as_mut());
    let mut sas_bytes = Zeroizing::new([0u8; 4]);
    expand("dern/v2/nmh-sas", sas_bytes.as_mut());
    let sas_num = u32::from_be_bytes(*sas_bytes) % 1_000_000;
    let sas_code = Zeroizing::new(format!("{sas_num:06}"));

    DerivedChannelKeys {
        c2s: SymmetricKey::from_bytes(*c2s),
        s2c: SymmetricKey::from_bytes(*s2c),
        sas_code,
    }
}

fn frame_aad(session_id: &str, origin: &str, direction: Direction, seq: u64) -> Transcript {
    let mut t = Transcript::new("dern/v1/nmh-frame");
    t.append_u64("version", u64::from(NMH_PROTOCOL_VERSION))
        .append_str("session_id", session_id)
        .append_str("origin", origin)
        .append_str("dir", direction.tag())
        .append_u64("seq", seq);
    t
}

fn seal_wire_frame<T: Serialize>(
    key: &SymmetricKey,
    session_id: &str,
    origin: &str,
    direction: Direction,
    seq: u64,
    value: &T,
) -> Result<NmhWireMessage> {
    let plain = Zeroizing::new(serde_json::to_vec(value)?);
    let aad = frame_aad(session_id, origin, direction, seq);
    let (nonce, ct) = key.seal(aad.as_bytes(), &plain);
    Ok(NmhWireMessage::Encrypted {
        session_id: session_id.to_owned(),
        seq,
        nonce_b64: BASE64_STD.encode(nonce.as_slice()),
        ct_b64: BASE64_STD.encode(ct.as_slice()),
    })
}

fn open_wire_frame<T: DeserializeOwned>(
    key: &SymmetricKey,
    session_id: &str,
    origin: &str,
    direction: Direction,
    expected_seq: u64,
    msg: &NmhWireMessage,
) -> Result<T> {
    let NmhWireMessage::Encrypted {
        session_id: msg_sid,
        seq,
        nonce_b64,
        ct_b64,
    } = msg
    else {
        return Err(AgentError::Protocol(
            "expected encrypted NMH wire frame".into(),
        ));
    };
    if msg_sid != session_id {
        return Err(AgentError::Unauthorized(
            "NMH frame session_id mismatch".into(),
        ));
    }
    if *seq != expected_seq {
        return Err(AgentError::Protocol(format!(
            "NMH frame sequence mismatch: expected {expected_seq}, got {seq}"
        )));
    }
    let nonce_bytes = BASE64_STD
        .decode(nonce_b64.as_bytes())
        .map_err(|e| AgentError::Protocol(format!("invalid NMH nonce base64: {e}")))?;
    let ct_bytes = BASE64_STD
        .decode(ct_b64.as_bytes())
        .map_err(|e| AgentError::Protocol(format!("invalid NMH ciphertext base64: {e}")))?;
    let nonce = Bytes(nonce_bytes);
    let aad = frame_aad(session_id, origin, direction, *seq);
    let plain = key
        .open("NMH frame", &nonce, aad.as_bytes(), &ct_bytes)
        .map_err(|_| AgentError::Crypto("NMH frame authentication failed".into()))?;
    Ok(serde_json::from_slice(&plain)?)
}

fn decode_b64_32(b64: &str, what: &str) -> Result<Zeroizing<[u8; 32]>> {
    let raw = Zeroizing::new(
        BASE64_STD
            .decode(b64.as_bytes())
            .map_err(|e| AgentError::Protocol(format!("invalid {what} base64: {e}")))?,
    );
    if raw.len() != 32 {
        return Err(AgentError::Protocol(format!(
            "expected 32 bytes for {what}, got {}",
            raw.len()
        )));
    }
    let mut arr = Zeroizing::new([0u8; 32]);
    arr.copy_from_slice(&raw);
    Ok(arr)
}

/// Pending client-side handshake awaiting [`NmhWireMessage::ServerHello`].
pub struct PendingNmhClientHandshake {
    origin: String,
    client_nonce: Zeroizing<[u8; 32]>,
    kem_key: KemKey,
}

impl PendingNmhClientHandshake {
    /// Initiates a fresh ephemeral X-Wing Native Messaging handshake for
    /// `origin`.
    #[must_use]
    pub fn initiate(origin: impl Into<String>) -> (Self, NmhWireMessage) {
        let origin = origin.into();
        let kem_key = KemKey::generate();
        let client_nonce = Zeroizing::new(random::<32>());
        let hello = NmhWireMessage::Hello {
            version: NMH_PROTOCOL_VERSION,
            origin: origin.clone(),
            client_nonce_commitment_b64: BASE64_STD.encode(client_nonce_commitment(&client_nonce)),
            client_kem_pub_b64: BASE64_STD.encode(kem_key.public_key().as_slice()),
        };
        (
            Self {
                origin,
                client_nonce,
                kem_key,
            },
            hello,
        )
    }

    /// Completes the handshake with the agent's [`NmhWireMessage::ServerHello`]
    /// and returns an established [`NmhClientSession`] together with the
    /// [`NmhWireMessage::RevealNonce`] to send next. The agent answers it with
    /// [`NmhWireMessage::NonceAccepted`] (see
    /// [`NmhClientSession::accept_nonce_acknowledgement`]).
    pub fn complete(self, msg: &NmhWireMessage) -> Result<(NmhClientSession, NmhWireMessage)> {
        let NmhWireMessage::ServerHello {
            version,
            session_id,
            server_nonce_b64,
            kem_enc_b64,
            kem_ct_b64,
            pairing_required,
        } = msg
        else {
            return match msg {
                NmhWireMessage::Error { code, message } => {
                    Err(AgentError::from_wire(*code, message.clone()))
                }
                _ => Err(AgentError::Protocol(
                    "expected ServerHello during NMH handshake".into(),
                )),
            };
        };
        if *version != NMH_PROTOCOL_VERSION {
            return Err(AgentError::Protocol(format!(
                "unsupported NMH version {version}"
            )));
        }
        let server_nonce = decode_b64_32(server_nonce_b64, "server_nonce")?;
        let enc_bytes = BASE64_STD
            .decode(kem_enc_b64.as_bytes())
            .map_err(|e| AgentError::Protocol(format!("invalid kem_enc base64: {e}")))?;
        let ct_bytes = BASE64_STD
            .decode(kem_ct_b64.as_bytes())
            .map_err(|e| AgentError::Protocol(format!("invalid kem_ct base64: {e}")))?;
        let aad = handshake_aad(
            *version,
            &self.origin,
            session_id,
            &client_nonce_commitment(&self.client_nonce),
            &server_nonce,
        );
        let plain = self
            .kem_key
            .open(
                "NMH handshake",
                b"dern/v1/nmh-handshake",
                aad.as_bytes(),
                &Sealed {
                    enc: Bytes(enc_bytes.clone()),
                    ct: Bytes(ct_bytes.clone()),
                },
            )
            .map_err(|_| AgentError::Crypto("NMH X-Wing handshake decryption failed".into()))?;
        let payload: KemSessionPayload = serde_json::from_slice(&plain)?;
        let payload_nonce = decode_b64_32(&payload.server_nonce_b64, "payload server_nonce")?;
        if *payload_nonce != *server_nonce {
            return Err(AgentError::Crypto(
                "NMH server nonce binding mismatch".into(),
            ));
        }
        let session_secret = decode_b64_32(&payload.session_secret_b64, "session_secret")?;
        let transcript_hash = HandshakeTranscript {
            version: *version,
            origin: &self.origin,
            client_nonce_commitment: &client_nonce_commitment(&self.client_nonce),
            client_kem_public_key: self.kem_key.public_key().as_slice(),
            session_id,
            server_nonce: &server_nonce,
            kem_encapsulation: &enc_bytes,
            kem_ciphertext: &ct_bytes,
            pairing_required: *pairing_required,
        }
        .hash();
        let keys = derive_channel_keys(&session_secret, &self.client_nonce, &transcript_hash);
        let reveal = NmhWireMessage::RevealNonce {
            session_id: session_id.clone(),
            client_nonce_b64: BASE64_STD.encode(*self.client_nonce),
        };
        let session = NmhClientSession {
            session_id: session_id.clone(),
            origin: self.origin.clone(),
            c2s_key: keys.c2s.clone(),
            s2c_key: keys.s2c.clone(),
            sas_code: (*keys.sas_code).clone(),
            pairing_required: *pairing_required,
            send_seq: 1,
            recv_seq: 1,
        };
        Ok((session, reveal))
    }
}

/// Established client-side E2E-encrypted Native Messaging session (browser
/// extension side).
pub struct NmhClientSession {
    session_id: String,
    origin: String,
    c2s_key: SymmetricKey,
    s2c_key: SymmetricKey,
    sas_code: String,
    pairing_required: bool,
    send_seq: u64,
    recv_seq: u64,
}

impl NmhClientSession {
    /// Session identifier assigned by `dern-agent`.
    #[must_use]
    pub fn session_id(&self) -> &str {
        &self.session_id
    }

    /// Validated caller extension origin.
    #[must_use]
    pub fn origin(&self) -> &str {
        &self.origin
    }

    /// 6-digit Short Authentication String (SAS) code to compare with `dern-agent`.
    #[must_use]
    pub fn sas_code(&self) -> &str {
        &self.sas_code
    }

    /// Whether `dern-agent` requires user SAS confirmation before processing
    /// secret requests.
    #[must_use]
    pub fn pairing_required(&self) -> bool {
        self.pairing_required
    }

    /// Checks the agent's reply to [`NmhWireMessage::RevealNonce`].
    pub fn accept_nonce_acknowledgement(&self, msg: &NmhWireMessage) -> Result<()> {
        match msg {
            NmhWireMessage::NonceAccepted { session_id } if *session_id == self.session_id => {
                Ok(())
            }
            NmhWireMessage::Error { code, message } => {
                Err(AgentError::from_wire(*code, message.clone()))
            }
            _ => Err(AgentError::Protocol(
                "expected NonceAccepted during NMH handshake".into(),
            )),
        }
    }

    /// Encrypts an [`AgentRequest`] for transmission over Native Messaging.
    pub fn seal_request(&mut self, req: &AgentRequest) -> Result<NmhWireMessage> {
        let seq = self.send_seq;
        let frame = seal_wire_frame(
            &self.c2s_key,
            &self.session_id,
            &self.origin,
            Direction::ClientToServer,
            seq,
            req,
        )?;
        self.send_seq = self
            .send_seq
            .checked_add(1)
            .ok_or_else(|| AgentError::Protocol("NMH sequence overflow".into()))?;
        Ok(frame)
    }

    /// Decrypts and authenticates an [`AgentResponse`] received from `dern-agent`.
    pub fn open_response(&mut self, msg: &NmhWireMessage) -> Result<AgentResponse> {
        if let NmhWireMessage::Error { code, message } = msg {
            return Err(AgentError::from_wire(*code, message.clone()));
        }
        let resp = open_wire_frame(
            &self.s2c_key,
            &self.session_id,
            &self.origin,
            Direction::ServerToClient,
            self.recv_seq,
            msg,
        )?;
        self.recv_seq = self
            .recv_seq
            .checked_add(1)
            .ok_or_else(|| AgentError::Protocol("NMH sequence overflow".into()))?;
        Ok(resp)
    }
}

impl Zeroize for NmhClientSession {
    fn zeroize(&mut self) {
        self.session_id.zeroize();
        self.origin.zeroize();
        self.c2s_key.zeroize();
        self.s2c_key.zeroize();
        self.sas_code.zeroize();
        self.pairing_required.zeroize();
        self.send_seq.zeroize();
        self.recv_seq.zeroize();
    }
}

impl Drop for NmhClientSession {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl ZeroizeOnDrop for NmhClientSession {}

/// Agent-side handshake values kept until the browser reveals its nonce.
struct AwaitingNonceReveal {
    session_secret: Zeroizing<[u8; 32]>,
    client_nonce_commitment: [u8; 32],
    /// Hash of `Hello` and `ServerHello` as the agent sent and received them.
    transcript_hash: [u8; 32],
}

/// Channel keys and SAS code, derived once the client nonce is revealed.
struct EstablishedChannel {
    c2s_key: SymmetricKey,
    s2c_key: SymmetricKey,
    sas_code: String,
}

impl Drop for EstablishedChannel {
    fn drop(&mut self) {
        self.c2s_key.zeroize();
        self.s2c_key.zeroize();
        self.sas_code.zeroize();
    }
}

/// Server-side E2E-encrypted Native Messaging session (`dern-agent` side). It
/// carries no keys and no SAS code until the browser has revealed the nonce
/// it committed to in `Hello`.
pub struct NmhServerSession {
    session_id: String,
    origin: String,
    awaiting_reveal: Option<AwaitingNonceReveal>,
    channel: Option<EstablishedChannel>,
    paired: bool,
    failed_sas_attempts: u8,
    created_at: u64,
    recv_seq: u64,
    send_seq: u64,
}

impl NmhServerSession {
    /// Accepts a client [`NmhWireMessage::Hello`], validates the caller origin
    /// against `allowlist`, seals a fresh session secret to the browser's
    /// ephemeral X-Wing key, and returns `(session, server_hello)`. The session
    /// is usable only after [`Self::accept_nonce_reveal`].
    pub fn accept_hello(
        hello: &NmhWireMessage,
        allowlist: &ExtensionAllowlist,
        require_pairing: bool,
        now_secs: u64,
    ) -> Result<(Self, NmhWireMessage)> {
        let NmhWireMessage::Hello {
            version,
            origin,
            client_nonce_commitment_b64,
            client_kem_pub_b64,
        } = hello
        else {
            return Err(AgentError::Protocol(
                "expected Hello message to start NMH session".into(),
            ));
        };
        if *version != NMH_PROTOCOL_VERSION {
            return Err(AgentError::Protocol(format!(
                "unsupported NMH version {version}: this dern-agent speaks version \
                 {NMH_PROTOCOL_VERSION}; update the Dern browser extension and dern-agent together"
            )));
        }
        let canonical_origin = validate_extension_origin(origin, allowlist)?;
        let client_nonce_commitment =
            *decode_b64_32(client_nonce_commitment_b64, "client_nonce_commitment")?;
        let kem_pub_bytes = BASE64_STD
            .decode(client_kem_pub_b64.as_bytes())
            .map_err(|e| AgentError::Protocol(format!("invalid client_kem_pub base64: {e}")))?;
        let client_kem_pub = KemPublicKey::from_bytes(&Bytes(kem_pub_bytes))
            .map_err(|e| AgentError::Protocol(format!("invalid X-Wing public key: {e}")))?;

        let session_id = hex(&random::<16>());
        let server_nonce = Zeroizing::new(random::<32>());
        let session_secret = Zeroizing::new(random::<32>());
        let payload = KemSessionPayload {
            session_secret_b64: BASE64_STD.encode(*session_secret),
            server_nonce_b64: BASE64_STD.encode(*server_nonce),
        };
        let payload_json = Zeroizing::new(serde_json::to_vec(&payload)?);
        let aad = handshake_aad(
            *version,
            &canonical_origin,
            &session_id,
            &client_nonce_commitment,
            &server_nonce,
        );
        let sealed = client_kem_pub
            .seal(b"dern/v1/nmh-handshake", aad.as_bytes(), &payload_json)
            .map_err(|e| AgentError::Crypto(format!("X-Wing seal failed: {e}")))?;
        let transcript_hash = HandshakeTranscript {
            version: NMH_PROTOCOL_VERSION,
            origin: &canonical_origin,
            client_nonce_commitment: &client_nonce_commitment,
            client_kem_public_key: client_kem_pub.as_slice(),
            session_id: &session_id,
            server_nonce: &server_nonce,
            kem_encapsulation: sealed.enc.as_slice(),
            kem_ciphertext: sealed.ct.as_slice(),
            pairing_required: require_pairing,
        }
        .hash();
        let server_hello = NmhWireMessage::ServerHello {
            version: NMH_PROTOCOL_VERSION,
            session_id: session_id.clone(),
            server_nonce_b64: BASE64_STD.encode(*server_nonce),
            kem_enc_b64: BASE64_STD.encode(sealed.enc.as_slice()),
            kem_ct_b64: BASE64_STD.encode(sealed.ct.as_slice()),
            pairing_required: require_pairing,
        };
        let session = Self {
            session_id,
            origin: canonical_origin,
            awaiting_reveal: Some(AwaitingNonceReveal {
                session_secret,
                client_nonce_commitment,
                transcript_hash,
            }),
            channel: None,
            paired: !require_pairing,
            failed_sas_attempts: 0,
            created_at: now_secs,
            recv_seq: 1,
            send_seq: 1,
        };
        Ok((session, server_hello))
    }

    /// Checks the browser's [`NmhWireMessage::RevealNonce`] against the
    /// commitment from `Hello`, derives the channel keys and SAS code, and
    /// returns the [`NmhWireMessage::NonceAccepted`] reply. A session accepts
    /// one reveal only.
    pub fn accept_nonce_reveal(&mut self, msg: &NmhWireMessage) -> Result<NmhWireMessage> {
        let NmhWireMessage::RevealNonce {
            session_id,
            client_nonce_b64,
        } = msg
        else {
            return Err(AgentError::Protocol(
                "expected RevealNonce during NMH handshake".into(),
            ));
        };
        if *session_id != self.session_id {
            return Err(AgentError::Unauthorized(
                "NMH reveal session_id mismatch".into(),
            ));
        }
        let Some(awaiting) = self.awaiting_reveal.take() else {
            return Err(AgentError::Protocol(
                "NMH client nonce has already been revealed".into(),
            ));
        };
        let client_nonce = decode_b64_32(client_nonce_b64, "client_nonce")?;
        if !constant_time_equal(
            &client_nonce_commitment(&client_nonce),
            &awaiting.client_nonce_commitment,
        ) {
            return Err(AgentError::Crypto(
                "NMH client nonce does not match its commitment".into(),
            ));
        }
        let keys = derive_channel_keys(
            &awaiting.session_secret,
            &client_nonce,
            &awaiting.transcript_hash,
        );
        self.channel = Some(EstablishedChannel {
            c2s_key: keys.c2s.clone(),
            s2c_key: keys.s2c.clone(),
            sas_code: (*keys.sas_code).clone(),
        });
        Ok(NmhWireMessage::NonceAccepted {
            session_id: self.session_id.clone(),
        })
    }

    fn established(&self) -> Result<&EstablishedChannel> {
        self.channel.as_ref().ok_or_else(|| {
            AgentError::Protocol("NMH handshake incomplete: client nonce not revealed".into())
        })
    }

    /// Unique session identifier.
    #[must_use]
    pub fn session_id(&self) -> &str {
        &self.session_id
    }

    /// Validated caller extension origin.
    #[must_use]
    pub fn origin(&self) -> &str {
        &self.origin
    }

    /// 6-digit Short Authentication String (SAS) code for user verification,
    /// or `None` until the browser has revealed its nonce.
    #[must_use]
    pub fn sas_code(&self) -> Option<&str> {
        self.channel
            .as_ref()
            .map(|channel| channel.sas_code.as_str())
    }

    /// Creation time in Unix seconds.
    #[must_use]
    pub fn created_at(&self) -> u64 {
        self.created_at
    }

    /// Whether the handshake is complete and SAS pairing has been confirmed
    /// (or was not required) for this session.
    #[must_use]
    pub fn is_paired(&self) -> bool {
        self.paired && self.channel.is_some()
    }

    /// Verifies and confirms the 6-digit SAS pairing code. Rejects after
    /// repeated failed attempts.
    pub fn confirm_pairing(&mut self, entered_code: &str) -> Result<()> {
        let expected = Zeroizing::new(self.established()?.sas_code.as_bytes().to_vec());
        if self.paired {
            return Ok(());
        }
        if self.failed_sas_attempts >= MAX_SAS_FAILURES {
            return Err(AgentError::Unauthorized(
                "too many failed NMH pairing attempts; restart Native Messaging session".into(),
            ));
        }
        let cleaned = entered_code.trim();
        if !constant_time_equal(&expected, cleaned.as_bytes()) {
            self.failed_sas_attempts = self.failed_sas_attempts.saturating_add(1);
            return Err(AgentError::Unauthorized(
                "NMH pairing SAS code does not match".into(),
            ));
        }
        self.paired = true;
        Ok(())
    }

    /// Decrypts and authenticates an incoming [`AgentRequest`]. If pairing has
    /// not yet been confirmed, rejects any operation other than
    /// [`AgentRequest::Status`] with [`AgentError::PairingRequired`].
    pub fn open_request(&mut self, msg: &NmhWireMessage) -> Result<AgentRequest> {
        let req: AgentRequest = open_wire_frame(
            &self.established()?.c2s_key,
            &self.session_id,
            &self.origin,
            Direction::ClientToServer,
            self.recv_seq,
            msg,
        )?;
        self.recv_seq = self
            .recv_seq
            .checked_add(1)
            .ok_or_else(|| AgentError::Protocol("NMH sequence overflow".into()))?;
        if !self.paired && !matches!(req, AgentRequest::Status) {
            return Err(AgentError::PairingRequired(format!(
                "confirm 6-digit SAS code for NMH session {}",
                self.session_id
            )));
        }
        Ok(req)
    }

    /// Encrypts an [`AgentResponse`] for transmission back to the browser.
    pub fn seal_response(&mut self, resp: &AgentResponse) -> Result<NmhWireMessage> {
        let seq = self.send_seq;
        let frame = seal_wire_frame(
            &self.established()?.s2c_key,
            &self.session_id,
            &self.origin,
            Direction::ServerToClient,
            seq,
            resp,
        )?;
        self.send_seq = self
            .send_seq
            .checked_add(1)
            .ok_or_else(|| AgentError::Protocol("NMH sequence overflow".into()))?;
        Ok(frame)
    }
}

impl Zeroize for NmhServerSession {
    fn zeroize(&mut self) {
        self.session_id.zeroize();
        self.origin.zeroize();
        // Dropping these zeroizes their secrets.
        self.awaiting_reveal = None;
        self.channel = None;
        self.paired.zeroize();
        self.failed_sas_attempts.zeroize();
        self.created_at.zeroize();
        self.recv_seq.zeroize();
        self.send_seq.zeroize();
    }
}

impl Drop for NmhServerSession {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl ZeroizeOnDrop for NmhServerSession {}

/// High-level E2E-encrypted Native Messaging channel over any framed stream
/// (`tokio::io::DuplexStream`, piped stdio, etc.).
pub struct NmhChannel<R, W, S> {
    reader: R,
    writer: W,
    session: S,
}

impl<R, W> NmhChannel<R, W, NmhClientSession>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    /// Performs the client-side X-Wing handshake over `(reader, writer)` and
    /// returns an encrypted [`NmhChannel`].
    pub async fn connect_client(
        mut reader: R,
        mut writer: W,
        origin: impl Into<String>,
    ) -> Result<Self> {
        let (pending, hello) = PendingNmhClientHandshake::initiate(origin);
        write_nmh_frame(&mut writer, &hello).await?;
        let reply: NmhWireMessage = read_nmh_frame(&mut reader)
            .await?
            .ok_or_else(|| AgentError::Protocol("EOF waiting for ServerHello".into()))?;
        let (session, reveal) = pending.complete(&reply)?;
        write_nmh_frame(&mut writer, &reveal).await?;
        let acknowledgement: NmhWireMessage = read_nmh_frame(&mut reader)
            .await?
            .ok_or_else(|| AgentError::Protocol("EOF waiting for NonceAccepted".into()))?;
        session.accept_nonce_acknowledgement(&acknowledgement)?;
        Ok(Self {
            reader,
            writer,
            session,
        })
    }

    /// Returns the 6-digit SAS code for this session.
    #[must_use]
    pub fn sas_code(&self) -> &str {
        self.session.sas_code()
    }

    /// Returns the assigned session identifier.
    #[must_use]
    pub fn session_id(&self) -> &str {
        self.session.session_id()
    }

    /// Encrypts and sends one [`AgentRequest`], then reads and decrypts the
    /// [`AgentResponse`].
    pub async fn call(&mut self, req: &AgentRequest) -> Result<AgentResponse> {
        let wire_req = self.session.seal_request(req)?;
        write_nmh_frame(&mut self.writer, &wire_req).await?;
        let wire_resp: NmhWireMessage = read_nmh_frame(&mut self.reader)
            .await?
            .ok_or_else(|| AgentError::Protocol("EOF waiting for NMH response".into()))?;
        self.session.open_response(&wire_resp)
    }
}

impl<R, W> NmhChannel<R, W, NmhServerSession>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    /// Accepts the client-side X-Wing handshake over `(reader, writer)` and
    /// returns an encrypted server [`NmhChannel`].
    pub async fn accept_server(
        mut reader: R,
        mut writer: W,
        allowlist: &ExtensionAllowlist,
        require_pairing: bool,
        now_secs: u64,
    ) -> Result<Self> {
        let hello: NmhWireMessage = read_nmh_frame(&mut reader)
            .await?
            .ok_or_else(|| AgentError::Protocol("EOF waiting for Hello".into()))?;
        let (mut session, server_hello) =
            match NmhServerSession::accept_hello(&hello, allowlist, require_pairing, now_secs) {
                Ok(ok) => ok,
                Err(e) => {
                    let _ = write_nmh_frame(
                        &mut writer,
                        &NmhWireMessage::Error {
                            code: e.code(),
                            message: e.to_string(),
                        },
                    )
                    .await;
                    return Err(e);
                }
            };
        write_nmh_frame(&mut writer, &server_hello).await?;
        let reveal: NmhWireMessage = read_nmh_frame(&mut reader)
            .await?
            .ok_or_else(|| AgentError::Protocol("EOF waiting for RevealNonce".into()))?;
        let acknowledgement = match session.accept_nonce_reveal(&reveal) {
            Ok(acknowledgement) => acknowledgement,
            Err(e) => {
                let _ = write_nmh_frame(
                    &mut writer,
                    &NmhWireMessage::Error {
                        code: e.code(),
                        message: e.to_string(),
                    },
                )
                .await;
                return Err(e);
            }
        };
        write_nmh_frame(&mut writer, &acknowledgement).await?;
        Ok(Self {
            reader,
            writer,
            session,
        })
    }

    /// Returns the 6-digit SAS code for this session.
    #[must_use]
    pub fn sas_code(&self) -> &str {
        self.session.sas_code().unwrap_or_default()
    }

    /// Confirms the 6-digit SAS pairing code.
    pub fn confirm_pairing(&mut self, code: &str) -> Result<()> {
        self.session.confirm_pairing(code)
    }

    /// Receives and decrypts the next [`AgentRequest`], or `None` on clean EOF.
    pub async fn recv_request(&mut self) -> Result<Option<AgentRequest>> {
        let Some(wire_req) = read_nmh_frame::<_, NmhWireMessage>(&mut self.reader).await? else {
            return Ok(None);
        };
        match self.session.open_request(&wire_req) {
            Ok(req) => Ok(Some(req)),
            Err(e) => {
                // Keep sequence synchronized or return an unencrypted/encrypted error.
                let err_resp = AgentResponse::Error {
                    code: e.code(),
                    message: e.to_string(),
                };
                let wire_err = self.session.seal_response(&err_resp)?;
                write_nmh_frame(&mut self.writer, &wire_err).await?;
                Err(e)
            }
        }
    }

    /// Encrypts and sends an [`AgentResponse`].
    pub async fn send_response(&mut self, resp: &AgentResponse) -> Result<()> {
        let wire_resp = self.session.seal_response(resp)?;
        write_nmh_frame(&mut self.writer, &wire_resp).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Pins the commitment bytes; `apps/extension/tests/crypto.nmh.test.ts`
    /// checks the same answer so both sides stay compatible.
    #[test]
    fn client_nonce_commitment_known_answer() {
        assert_eq!(
            hex(&client_nonce_commitment(&[0x42; 32])),
            "8d16bf6bdd01cf57cd5d75fb4fbaa6f6f66455b8dc93b88fa6b0b7922409a145"
        );
    }

    /// Pins the transcript hash, channel key and SAS code for fixed inputs;
    /// `apps/extension/tests/crypto.nmh.test.ts` checks the same answers.
    #[test]
    fn channel_key_derivation_known_answer() {
        let transcript_hash = HandshakeTranscript {
            version: 2,
            origin: "chrome-extension://abcdefghijklmnopabcdefghijklmnop/",
            client_nonce_commitment: &[0x01; 32],
            client_kem_public_key: &[0x02; 8],
            session_id: "0123456789abcdef0123456789abcdef",
            server_nonce: &[0x03; 32],
            kem_encapsulation: &[0x04; 8],
            kem_ciphertext: &[0x05; 8],
            pairing_required: true,
        }
        .hash();
        let keys = derive_channel_keys(&[0x11; 32], &[0x22; 32], &transcript_hash);
        assert_eq!(
            hex(&transcript_hash),
            "5a82da49d067a4e809062a2023ab3b370229db1cd7bab4cf263e6850d415ee56"
        );
        assert_eq!(
            hex(keys.c2s.expose()),
            "3a680afc4641283d8f6104517baa48188748d456d1cddd67756b5cf43345270f"
        );
        assert_eq!(&*keys.sas_code, "489693");
    }

    /// An extension that predates the nonce commitment gets a clear version
    /// error rather than a JSON parse failure.
    #[test]
    fn version_one_hello_is_refused_with_an_update_hint() {
        let origin = "chrome-extension://abcdefghijklmnopabcdefghijklmnop/";
        let allowlist = ExtensionAllowlist::new([origin]).unwrap();
        let hello: NmhWireMessage = serde_json::from_value(serde_json::json!({
            "type": "hello",
            "version": 1,
            "origin": origin,
            "client_nonce_b64": BASE64_STD.encode([0u8; 32]),
            "client_kem_pub_b64": BASE64_STD.encode(KemKey::generate().public_key().as_slice()),
        }))
        .unwrap();
        let Err(AgentError::Protocol(message)) =
            NmhServerSession::accept_hello(&hello, &allowlist, true, 0)
        else {
            panic!("expected a protocol error");
        };
        assert!(message.contains("update the Dern browser extension"));
    }

    /// A relay that swaps the browser's X-Wing key, opens the session secret
    /// with its own key and seals it again to the browser's key (with the same
    /// AAD, which it can compute) leaves the two sides with different
    /// transcripts, so their keys and SAS codes differ.
    #[test]
    fn relay_that_swaps_the_kem_key_gets_different_codes() {
        let origin = "chrome-extension://abcdefghijklmnopabcdefghijklmnop/";
        let allowlist = ExtensionAllowlist::new([origin]).unwrap();
        let (pending, hello) = PendingNmhClientHandshake::initiate(origin);
        let NmhWireMessage::Hello {
            version,
            origin: hello_origin,
            client_nonce_commitment_b64,
            client_kem_pub_b64,
        } = hello
        else {
            panic!("expected Hello");
        };

        let relay_key = KemKey::generate();
        let relayed_hello = NmhWireMessage::Hello {
            version,
            origin: hello_origin,
            client_nonce_commitment_b64: client_nonce_commitment_b64.clone(),
            client_kem_pub_b64: BASE64_STD.encode(relay_key.public_key().as_slice()),
        };
        let (mut server, server_hello) =
            NmhServerSession::accept_hello(&relayed_hello, &allowlist, false, 0).unwrap();
        let NmhWireMessage::ServerHello {
            version,
            session_id,
            server_nonce_b64,
            kem_enc_b64,
            kem_ct_b64,
            pairing_required,
        } = server_hello
        else {
            panic!("expected ServerHello");
        };

        let commitment = decode_b64_32(&client_nonce_commitment_b64, "commitment").unwrap();
        let server_nonce = decode_b64_32(&server_nonce_b64, "server_nonce").unwrap();
        let aad = handshake_aad(version, origin, &session_id, &commitment, &server_nonce);
        let payload = relay_key
            .open(
                "relay",
                b"dern/v1/nmh-handshake",
                aad.as_bytes(),
                &Sealed {
                    enc: Bytes(BASE64_STD.decode(kem_enc_b64).unwrap()),
                    ct: Bytes(BASE64_STD.decode(kem_ct_b64).unwrap()),
                },
            )
            .unwrap();
        let client_key =
            KemPublicKey::from_bytes(&Bytes(BASE64_STD.decode(client_kem_pub_b64).unwrap()))
                .unwrap();
        let resealed = client_key
            .seal(b"dern/v1/nmh-handshake", aad.as_bytes(), &payload)
            .unwrap();
        let forged_server_hello = NmhWireMessage::ServerHello {
            version,
            session_id,
            server_nonce_b64,
            kem_enc_b64: BASE64_STD.encode(resealed.enc.as_slice()),
            kem_ct_b64: BASE64_STD.encode(resealed.ct.as_slice()),
            pairing_required,
        };

        // Before the fix both sides derived the same keys here.
        let (mut client, reveal) = pending.complete(&forged_server_hello).unwrap();
        server.accept_nonce_reveal(&reveal).unwrap();
        assert_ne!(server.sas_code(), Some(client.sas_code()));
        let request = client.seal_request(&AgentRequest::Status).unwrap();
        assert!(server.open_request(&request).is_err());
    }

    /// The Chromium ID is pinned by the manifest key in
    /// `apps/extension/scripts/build.mjs`; its tests check the same ID.
    #[test]
    fn default_allowlist_admits_the_official_builds_only() {
        let mut set = BTreeSet::new();
        for &d in DEFAULT_ALLOWED_ORIGINS {
            set.insert(normalize_extension_origin(d).expect("default origin is valid"));
        }
        let defaults = ExtensionAllowlist { origins: set };
        assert!(defaults.contains("dern@rawkode.academy"));
        assert!(defaults.contains("chrome-extension://lknjbncofofgcgdcdkaenhcpljimjhoa/"));
        assert!(!defaults.contains("chrome-extension://abcdefghijklmnopabcdefghijklmnop/"));
    }
}
