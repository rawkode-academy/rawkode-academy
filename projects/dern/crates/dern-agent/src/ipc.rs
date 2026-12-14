//! OS-authenticated local IPC transport for `dern-agent`.
//!
//! * **Unix:** `UnixListener` / `UnixStream` inside a `0o700` directory with
//!   `0o600` socket permissions, protected by a cross-process advisory file lock
//!   so a second daemon never clobbers a live socket, verifying peer UID on
//!   both client and server via `UnixStream::peer_cred()`, and inspecting peer
//!   PID/executable.
//! * **Windows:** Named Pipe listener/client with `reject_remote_clients(true)`
//!   and per-user SID pipe naming. The pipe name is predictable and safe Rust
//!   cannot set a pipe DACL or ask for the server's process token, so another
//!   local account could create the pipe first. The agent therefore writes a
//!   fresh random key to a file under `%LOCALAPPDATA%` (readable only by its
//!   user) each time it binds, and both ends prove they know that key with an
//!   HMAC challenge-response before the client sends any request. A client
//!   refuses a pipe server that cannot prove it, so a squatted pipe never
//!   sees a passphrase.

use std::path::{Path, PathBuf};
use std::sync::Arc;
#[cfg(windows)]
use std::time::Duration;

use serde::{Serialize, de::DeserializeOwned};
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _};
use zeroize::Zeroizing;

use crate::error::{AgentError, Result};

/// Maximum IPC frame size (4 MiB).
pub const MAX_IPC_FRAME_BYTES: usize = 4 * 1024 * 1024;

/// Environment variable overriding the default agent IPC socket / pipe path.
pub const AGENT_SOCKET_ENV: &str = "DERN_AGENT_SOCK";

/// Authenticated identity of a connected local IPC peer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerIdentity {
    /// OS user ID of the peer process (Unix).
    pub uid: Option<u32>,
    /// OS group ID of the peer process (Unix).
    pub gid: Option<u32>,
    /// OS process ID of the peer, if reported by the kernel.
    pub pid: Option<u32>,
    /// Resolved peer executable path, if accessible.
    pub executable: Option<PathBuf>,
    /// Peer process command name, if accessible.
    pub process_name: Option<String>,
}

/// Policy enforced when accepting IPC connections.
#[derive(Debug, Clone, Default)]
pub struct PeerPolicy {
    /// When `Some`, only peer executables matching one of these paths are
    /// accepted (in addition to same-UID authentication).
    pub allowed_executables: Option<Vec<PathBuf>>,
}

impl PeerPolicy {
    /// Checks whether `peer` is permitted to talk to the agent.
    pub fn check(&self, peer: &PeerIdentity) -> Result<()> {
        if let Some(allowed) = &self.allowed_executables {
            let Some(exe) = peer.executable.as_ref() else {
                return Err(AgentError::Unauthorized(
                    "peer executable path could not be verified against allowlist".into(),
                ));
            };
            if !executable_matches(exe, allowed) {
                return Err(AgentError::Unauthorized(format!(
                    "peer executable {} is not in the allowed list",
                    exe.display()
                )));
            }
        }
        Ok(())
    }
}

/// Whether `executable` is one of `allowed`, comparing canonical paths.
pub(crate) fn executable_matches(executable: &Path, allowed: &[PathBuf]) -> bool {
    let canonical_exe =
        std::fs::canonicalize(executable).unwrap_or_else(|_| executable.to_path_buf());
    allowed.iter().any(|candidate| {
        std::fs::canonicalize(candidate).unwrap_or_else(|_| candidate.clone()) == canonical_exe
    })
}

/// Returns the default OS-appropriate IPC socket path or Named Pipe address.
pub fn default_socket_path() -> Result<PathBuf> {
    if let Some(overridden) = std::env::var_os(AGENT_SOCKET_ENV) {
        let s = overridden.to_string_lossy();
        let trimmed = s.trim();
        if trimmed.is_empty() || trimmed.contains('\0') {
            return Err(AgentError::Ipc(format!(
                "{AGENT_SOCKET_ENV} must not be empty or contain NUL bytes"
            )));
        }
        return Ok(PathBuf::from(trimmed));
    }

    #[cfg(target_os = "macos")]
    {
        if let Some(runtime_dir) = std::env::var_os("XDG_RUNTIME_DIR").filter(|v| !v.is_empty()) {
            return Ok(PathBuf::from(runtime_dir).join("dern").join("agent.sock"));
        }
        let home = std::env::var_os("HOME")
            .filter(|v| !v.is_empty())
            .ok_or_else(|| AgentError::Ipc("HOME is not set for default socket path".into()))?;
        let home_path = PathBuf::from(home);
        let group_containers = home_path.join("Library").join("Group Containers");
        let team = std::env::var("DERN_APPLE_TEAM_ID")
            .ok()
            .filter(|s| {
                !s.is_empty() && s.len() <= 32 && s.bytes().all(|b| b.is_ascii_alphanumeric())
            })
            .unwrap_or_else(|| "academy".to_owned());
        let bundle_dir = if team == "academy" {
            "academy.rawkode.dern".to_owned()
        } else {
            format!("{team}.academy.rawkode.dern")
        };
        if group_containers.exists() {
            return Ok(group_containers.join(bundle_dir).join("agent.sock"));
        }
        Ok(home_path.join(".dern").join("agent.sock"))
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Some(runtime_dir) = std::env::var_os("XDG_RUNTIME_DIR").filter(|v| !v.is_empty()) {
            return Ok(PathBuf::from(runtime_dir).join("dern").join("agent.sock"));
        }
        let home = std::env::var_os("HOME")
            .filter(|v| !v.is_empty())
            .ok_or_else(|| {
                AgentError::Ipc(
                    "neither XDG_RUNTIME_DIR nor HOME is set for default socket path".into(),
                )
            })?;
        Ok(PathBuf::from(home).join(".dern").join("agent.sock"))
    }

    #[cfg(windows)]
    {
        let sid_tag = windows_user_sid_tag()?;
        Ok(PathBuf::from(format!(r"\\.\pipe\dern-agent-{sid_tag}")))
    }
}

/// Returns the IPC socket path associated with an explicit Dern `home`
/// directory (`<home>/agent.sock` on Unix, or a deterministic per-home pipe
/// scoped to the current user SID on Windows).
#[must_use]
pub fn socket_path_for_home(home: &Path) -> PathBuf {
    if let Some(overridden) = std::env::var_os(AGENT_SOCKET_ENV) {
        let s = overridden.to_string_lossy();
        let trimmed = s.trim();
        if !trimmed.is_empty() && !trimmed.contains('\0') {
            return PathBuf::from(trimmed);
        }
    }
    #[cfg(unix)]
    {
        home.join("agent.sock")
    }
    #[cfg(windows)]
    {
        let sid = windows_user_sid_tag().unwrap_or_else(|_| "user".to_owned());
        let digest = dern_core::encoding::sha256(home.to_string_lossy().as_bytes());
        let tag = dern_core::encoding::hex(&digest[..8]);
        PathBuf::from(format!(r"\\.\pipe\dern-agent-{sid}-{tag}"))
    }
}

/// Writes a single length-prefixed JSON frame (4-byte little-endian `u32` +
/// payload) with zeroized serialization buffer.
pub async fn write_ipc_frame<W, T>(writer: &mut W, value: &T) -> Result<()>
where
    W: AsyncWrite + Unpin,
    T: Serialize,
{
    let payload = Zeroizing::new(serde_json::to_vec(value)?);
    if payload.is_empty() || payload.len() > MAX_IPC_FRAME_BYTES {
        return Err(AgentError::Protocol(format!(
            "IPC frame size {} out of bounds (1..={MAX_IPC_FRAME_BYTES})",
            payload.len()
        )));
    }
    let len = u32::try_from(payload.len())
        .map_err(|_| AgentError::Protocol("IPC frame length overflow".into()))?;
    writer.write_all(&len.to_le_bytes()).await?;
    writer.write_all(&payload).await?;
    writer.flush().await?;
    Ok(())
}

/// Reads a single length-prefixed JSON frame (4-byte little-endian `u32` +
/// payload) into a zeroizing buffer. Returns `Ok(None)` on clean EOF at a
/// frame boundary.
pub async fn read_ipc_frame<R, T>(reader: &mut R) -> Result<Option<T>>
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
                "unexpected EOF reading IPC frame length".into(),
            ));
        }
        read_so_far += n;
    }
    let len = u32::from_le_bytes(len_buf) as usize;
    if len == 0 || len > MAX_IPC_FRAME_BYTES {
        return Err(AgentError::Protocol(format!(
            "IPC frame size {len} exceeds maximum {MAX_IPC_FRAME_BYTES}"
        )));
    }
    let mut buf = Zeroizing::new(vec![0u8; len]);
    reader.read_exact(buf.as_mut_slice()).await?;
    let val = serde_json::from_slice(&buf)?;
    Ok(Some(val))
}

/// Platform-abstracted IPC stream returned by [`IpcListener::accept`] and
/// [`connect_ipc`].
pub struct IpcStream {
    inner: PlatformStream,
    peer: PeerIdentity,
    /// Pipe key a Windows server stream must prove before its first message.
    #[cfg(windows)]
    pending_server_handshake: Option<Arc<Zeroizing<[u8; pipe_handshake::PIPE_KEY_BYTES]>>>,
}

impl IpcStream {
    /// Returns the authenticated identity of the remote peer.
    #[must_use]
    pub fn peer(&self) -> &PeerIdentity {
        &self.peer
    }

    /// Sends one typed request/response message.
    pub async fn send<T: Serialize>(&mut self, msg: &T) -> Result<()> {
        #[cfg(windows)]
        self.complete_server_handshake().await?;
        match &mut self.inner {
            #[cfg(unix)]
            PlatformStream::Unix(stream) => write_ipc_frame(stream, msg).await,
            #[cfg(windows)]
            PlatformStream::WindowsServer(stream) => write_ipc_frame(stream, msg).await,
            #[cfg(windows)]
            PlatformStream::WindowsClient(stream) => write_ipc_frame(stream, msg).await,
        }
    }

    /// Receives one typed request/response message, or `None` on clean EOF.
    pub async fn recv<T: DeserializeOwned>(&mut self) -> Result<Option<T>> {
        #[cfg(windows)]
        self.complete_server_handshake().await?;
        match &mut self.inner {
            #[cfg(unix)]
            PlatformStream::Unix(stream) => read_ipc_frame(stream).await,
            #[cfg(windows)]
            PlatformStream::WindowsServer(stream) => read_ipc_frame(stream).await,
            #[cfg(windows)]
            PlatformStream::WindowsClient(stream) => read_ipc_frame(stream).await,
        }
    }

    /// Runs the server side of the pipe handshake once, before the first
    /// message on an accepted Windows pipe. It runs here, on the connection's
    /// own task, so a client that stalls cannot block the accept loop.
    #[cfg(windows)]
    async fn complete_server_handshake(&mut self) -> Result<()> {
        let Some(key) = self.pending_server_handshake.take() else {
            return Ok(());
        };
        let PlatformStream::WindowsServer(stream) = &mut self.inner else {
            return Ok(());
        };
        tokio::time::timeout(PIPE_HANDSHAKE_TIMEOUT, pipe_handshake::server(stream, &key))
            .await
            .map_err(|_| AgentError::Unauthorized("named pipe handshake timed out".into()))?
    }
}

/// Time allowed for the named pipe handshake on either side.
#[cfg(windows)]
const PIPE_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);

/// HMAC challenge-response that proves both ends of a Windows named pipe know
/// the per-bind key in a file only the agent's user can read.
///
/// Only the Windows pipe uses it, but it is plain framed I/O that needs no
/// real pipe, so it is compiled, linted and tested on every platform.
// Unused outside Windows; compiled there anyway so every platform's lints
// and tests cover it.
#[cfg_attr(not(windows), allow(dead_code))]
mod pipe_handshake {
    use std::path::{Path, PathBuf};

    use dern_core::crypto::random;
    use dern_core::encoding::{Bytes, Transcript, hex, sha256};
    use hmac::{Hmac, Mac as _};
    use serde::{Deserialize, Serialize};
    use sha2::Sha256;
    use tokio::io::{AsyncRead, AsyncWrite};
    use zeroize::Zeroizing;

    use super::{read_ipc_frame, write_ipc_frame};
    use crate::error::{AgentError, AgentErrorCode, Result};
    use crate::protocol::AgentResponse;

    /// Length of the pipe key and of each nonce.
    pub(crate) const PIPE_KEY_BYTES: usize = 32;

    /// Names this handshake on the wire, so either end can tell a peer from
    /// before it (or from a later version) and say so.
    pub(crate) const PROTOCOL: &str = "dern-agent-pipe/1";

    /// Shown to a client that sent a request without the handshake: one
    /// built before the named pipe was authenticated.
    pub(crate) const OLDER_CLIENT: &str = "this dern-agent authenticates its named pipe; \
        update the program that connected, which is older than the agent";

    /// Shown when the server does not answer the handshake: most likely an
    /// agent built before the named pipe was authenticated.
    pub(crate) const OLDER_AGENT: &str = "dern-agent did not prove itself on the named pipe; \
        if it is an older version, restart it";

    #[derive(Serialize, Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    struct ClientHello {
        protocol: String,
        client_nonce: Bytes,
    }

    #[derive(Serialize, Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    struct ServerHello {
        protocol: String,
        server_nonce: Bytes,
        server_proof: Bytes,
    }

    /// The first frame each end reads: the expected message, or anything
    /// else, which is skipped without being kept.
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Expected<T> {
        Message(T),
        Other(serde::de::IgnoredAny),
    }

    #[derive(Serialize, Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    struct ClientProof {
        client_proof: Bytes,
    }

    fn proof(
        key: &[u8; PIPE_KEY_BYTES],
        role: &str,
        client_nonce: &[u8],
        server_nonce: &[u8],
    ) -> Hmac<Sha256> {
        let mut mac = <Hmac<Sha256> as hmac::Mac>::new_from_slice(key)
            .expect("32-byte key valid for HMAC-SHA256");
        let mut transcript = Transcript::new("dern/v1/agent-pipe-handshake");
        transcript
            .append_str("role", role)
            .append("client_nonce", client_nonce)
            .append("server_nonce", server_nonce);
        mac.update(transcript.as_bytes());
        mac
    }

    fn check_nonce(nonce: &Bytes) -> Result<()> {
        if nonce.as_slice().len() == PIPE_KEY_BYTES {
            Ok(())
        } else {
            Err(AgentError::Unauthorized(
                "named pipe handshake nonce has the wrong length".into(),
            ))
        }
    }

    async fn expect_frame<S, T>(stream: &mut S) -> Result<T>
    where
        S: AsyncRead + Unpin,
        T: serde::de::DeserializeOwned,
    {
        read_ipc_frame(stream).await?.ok_or_else(|| {
            AgentError::Unauthorized("named pipe closed during the handshake".into())
        })
    }

    /// Client side: refuses the server unless it proves it knows `key`. The
    /// client sends nothing but a random nonce until the server has proved it.
    pub(crate) async fn client<S>(stream: &mut S, key: &[u8; PIPE_KEY_BYTES]) -> Result<()>
    where
        S: AsyncRead + AsyncWrite + Unpin,
    {
        let client_nonce = random::<PIPE_KEY_BYTES>();
        write_ipc_frame(
            stream,
            &ClientHello {
                protocol: PROTOCOL.to_owned(),
                client_nonce: Bytes::from(client_nonce),
            },
        )
        .await?;
        let reply = match read_ipc_frame::<_, Expected<ServerHello>>(stream).await {
            Ok(Some(Expected::Message(reply))) if reply.protocol == PROTOCOL => reply,
            Ok(_) | Err(AgentError::Json(_)) => {
                return Err(AgentError::Unauthorized(OLDER_AGENT.into()));
            }
            Err(error) => return Err(error),
        };
        check_nonce(&reply.server_nonce)?;
        proof(key, "server", &client_nonce, reply.server_nonce.as_slice())
            .verify_slice(reply.server_proof.as_slice())
            .map_err(|_| {
                AgentError::Unauthorized(
                    "named pipe server could not prove it is this user's dern-agent".into(),
                )
            })?;
        let client_proof = proof(key, "client", &client_nonce, reply.server_nonce.as_slice())
            .finalize()
            .into_bytes();
        write_ipc_frame(
            stream,
            &ClientProof {
                client_proof: Bytes::from(client_proof.as_slice()),
            },
        )
        .await
    }

    /// Server side: proves it knows `key`, then refuses the client unless it
    /// proves the same.
    pub(crate) async fn server<S>(stream: &mut S, key: &[u8; PIPE_KEY_BYTES]) -> Result<()>
    where
        S: AsyncRead + AsyncWrite + Unpin,
    {
        let hello = match expect_frame::<_, Expected<ClientHello>>(stream).await? {
            Expected::Message(hello) if hello.protocol == PROTOCOL => hello,
            _ => {
                // An older client sends its request at once. Answer in the
                // form it reads, so it can say what is wrong, then hang up.
                let _ = write_ipc_frame(
                    stream,
                    &AgentResponse::Error {
                        code: AgentErrorCode::Unauthorized,
                        message: OLDER_CLIENT.into(),
                    },
                )
                .await;
                return Err(AgentError::Unauthorized(OLDER_CLIENT.into()));
            }
        };
        check_nonce(&hello.client_nonce)?;
        let server_nonce = random::<PIPE_KEY_BYTES>();
        let server_proof = proof(key, "server", hello.client_nonce.as_slice(), &server_nonce)
            .finalize()
            .into_bytes();
        write_ipc_frame(
            stream,
            &ServerHello {
                protocol: PROTOCOL.to_owned(),
                server_nonce: Bytes::from(server_nonce),
                server_proof: Bytes::from(server_proof.as_slice()),
            },
        )
        .await?;
        let reply: ClientProof = expect_frame(stream).await?;
        proof(key, "client", hello.client_nonce.as_slice(), &server_nonce)
            .verify_slice(reply.client_proof.as_slice())
            .map_err(|_| {
                AgentError::Unauthorized(
                    "named pipe client could not prove it belongs to this user".into(),
                )
            })
    }

    /// Path of the key file for `pipe_name` inside the user-private `directory`.
    pub(crate) fn key_path(directory: &Path, pipe_name: &Path) -> PathBuf {
        let digest = sha256(pipe_name.to_string_lossy().as_bytes());
        directory.join(format!("{}.key", hex(&digest[..16])))
    }

    /// Writes a fresh random key to `path` and returns it.
    pub(crate) fn write_fresh_key(path: &Path) -> Result<Zeroizing<[u8; PIPE_KEY_BYTES]>> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| {
                AgentError::Ipc(format!(
                    "creating pipe key directory {}: {e}",
                    parent.display()
                ))
            })?;
        }
        let key = Zeroizing::new(random::<PIPE_KEY_BYTES>());
        std::fs::write(path, key.as_slice())
            .map_err(|e| AgentError::Ipc(format!("writing pipe key {}: {e}", path.display())))?;
        Ok(key)
    }

    /// Reads the key the agent wrote to `path`.
    pub(crate) fn read_key(path: &Path) -> Result<Zeroizing<[u8; PIPE_KEY_BYTES]>> {
        let raw = Zeroizing::new(std::fs::read(path).map_err(|e| {
            AgentError::Ipc(format!(
                "reading pipe key {} (is dern-agent running?): {e}",
                path.display()
            ))
        })?);
        let mut key = Zeroizing::new([0u8; PIPE_KEY_BYTES]);
        if raw.len() != PIPE_KEY_BYTES {
            return Err(AgentError::Unauthorized(format!(
                "pipe key {} has the wrong length",
                path.display()
            )));
        }
        key.copy_from_slice(&raw);
        Ok(key)
    }
}

/// Directory that holds the per-bind pipe keys. `%LOCALAPPDATA%` is readable
/// only by the user, SYSTEM and administrators.
#[cfg(windows)]
fn pipe_key_directory() -> Result<PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA")
        .filter(|v| !v.is_empty())
        .ok_or_else(|| AgentError::Ipc("LOCALAPPDATA is not set for the pipe key".into()))?;
    Ok(PathBuf::from(local).join("dern").join("agent-pipes"))
}

enum PlatformStream {
    #[cfg(unix)]
    Unix(tokio::net::UnixStream),
    #[cfg(windows)]
    WindowsServer(tokio::net::windows::named_pipe::NamedPipeServer),
    #[cfg(windows)]
    WindowsClient(tokio::net::windows::named_pipe::NamedPipeClient),
}

/// Platform-abstracted OS-authenticated IPC listener.
pub struct IpcListener {
    address: PathBuf,
    policy: Arc<PeerPolicy>,
    inner: PlatformListener,
}

impl IpcListener {
    /// Binds an OS-authenticated IPC listener at `address`.
    pub fn bind(address: impl AsRef<Path>, policy: PeerPolicy) -> Result<Self> {
        let addr = address.as_ref().to_path_buf();
        let inner = PlatformListener::bind(&addr)?;
        Ok(Self {
            address: addr,
            policy: Arc::new(policy),
            inner,
        })
    }

    /// Returns the bound IPC socket path or pipe address.
    #[must_use]
    pub fn address(&self) -> &Path {
        &self.address
    }

    /// Accepts and authenticates one incoming peer connection.
    pub async fn accept(&mut self) -> Result<IpcStream> {
        self.inner.accept(&self.policy).await
    }
}

/// Connects to an OS-authenticated IPC listener at `address`.
pub async fn connect_ipc(address: impl AsRef<Path>) -> Result<IpcStream> {
    PlatformClient::connect(address.as_ref()).await
}

#[cfg(unix)]
pub(crate) struct UnixSocketListener {
    listener: tokio::net::UnixListener,
    socket_path: PathBuf,
    lock_path: PathBuf,
    _lock_file: std::fs::File,
}

#[cfg(unix)]
impl Drop for UnixSocketListener {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.socket_path);
        let _ = std::fs::remove_file(&self.lock_path);
    }
}

#[cfg(unix)]
impl UnixSocketListener {
    pub(crate) fn bind(socket_path: &Path) -> Result<Self> {
        use std::os::unix::fs::{
            FileTypeExt as _, MetadataExt as _, OpenOptionsExt as _, PermissionsExt as _,
        };

        let dir = socket_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .ok_or_else(|| {
                AgentError::Ipc("IPC socket path must have a parent directory".into())
            })?;
        ensure_secure_socket_dir(dir)?;

        let lock_path = socket_lock_path(socket_path);
        let mut lock_opts = std::fs::OpenOptions::new();
        lock_opts.read(true).write(true).create(true).mode(0o600);
        let lock_file = lock_opts
            .open(&lock_path)
            .map_err(|e| AgentError::Ipc(format!("opening {}: {e}", lock_path.display())))?;
        let lock_meta = std::fs::symlink_metadata(&lock_path)
            .map_err(|e| AgentError::Ipc(format!("stat {}: {e}", lock_path.display())))?;
        if lock_meta.file_type().is_symlink()
            || lock_meta.uid() != rustix::process::geteuid().as_raw()
        {
            return Err(AgentError::Unauthorized(format!(
                "insecure socket lock file {}",
                lock_path.display()
            )));
        }
        std::fs::set_permissions(&lock_path, std::fs::Permissions::from_mode(0o600))
            .map_err(|e| AgentError::Ipc(format!("chmod {}: {e}", lock_path.display())))?;

        lock_file.try_lock().map_err(|e| match e {
            std::fs::TryLockError::WouldBlock => AgentError::Ipc(format!(
                "socket {} is already in use",
                socket_path.display()
            )),
            std::fs::TryLockError::Error(err) => {
                AgentError::Ipc(format!("locking {}: {err}", lock_path.display()))
            }
        })?;

        match std::fs::symlink_metadata(socket_path) {
            Ok(meta) => {
                if !meta.file_type().is_socket() {
                    return Err(AgentError::Ipc(format!(
                        "refusing to unlink non-socket path {}",
                        socket_path.display()
                    )));
                }
                std::fs::remove_file(socket_path).map_err(|e| {
                    AgentError::Ipc(format!(
                        "removing stale socket {}: {e}",
                        socket_path.display()
                    ))
                })?;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                return Err(AgentError::Ipc(format!(
                    "inspecting {}: {e}",
                    socket_path.display()
                )));
            }
        }

        let listener = tokio::net::UnixListener::bind(socket_path).map_err(|e| {
            AgentError::Ipc(format!(
                "binding unix socket {}: {e}",
                socket_path.display()
            ))
        })?;
        std::fs::set_permissions(socket_path, std::fs::Permissions::from_mode(0o600)).map_err(
            |e| {
                AgentError::Ipc(format!(
                    "setting 0600 permissions on {}: {e}",
                    socket_path.display()
                ))
            },
        )?;

        Ok(Self {
            listener,
            socket_path: socket_path.to_path_buf(),
            lock_path,
            _lock_file: lock_file,
        })
    }

    pub(crate) fn socket_path(&self) -> &Path {
        &self.socket_path
    }

    pub(crate) async fn accept_verified(
        &mut self,
        policy: &PeerPolicy,
    ) -> Result<(tokio::net::UnixStream, PeerIdentity)> {
        let (stream, _addr) = self
            .listener
            .accept()
            .await
            .map_err(|e| AgentError::Ipc(format!("accepting unix connection: {e}")))?;
        let peer = verify_unix_peer(&stream)?;
        policy.check(&peer)?;
        Ok((stream, peer))
    }
}

#[cfg(unix)]
struct PlatformListener(UnixSocketListener);

#[cfg(unix)]
fn socket_lock_path(socket_path: &Path) -> PathBuf {
    let mut os = socket_path.as_os_str().to_owned();
    os.push(".lock");
    PathBuf::from(os)
}

#[cfg(unix)]
fn ensure_secure_socket_dir(dir: &Path) -> Result<()> {
    use std::os::unix::fs::{DirBuilderExt as _, MetadataExt as _, PermissionsExt as _};

    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true).mode(0o700);
    builder
        .create(dir)
        .map_err(|e| AgentError::Ipc(format!("creating socket dir {}: {e}", dir.display())))?;

    let meta = std::fs::symlink_metadata(dir)
        .map_err(|e| AgentError::Ipc(format!("checking socket dir {}: {e}", dir.display())))?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(AgentError::Ipc(format!(
            "socket directory {} must be a real directory, not a symlink",
            dir.display()
        )));
    }
    let my_uid = rustix::process::geteuid().as_raw();
    if meta.uid() != my_uid {
        return Err(AgentError::Unauthorized(format!(
            "socket directory {} is owned by uid {}, expected {my_uid}",
            dir.display(),
            meta.uid()
        )));
    }
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
        .map_err(|e| AgentError::Ipc(format!("chmod 0700 {}: {e}", dir.display())))?;
    Ok(())
}

#[cfg(unix)]
impl PlatformListener {
    fn bind(socket_path: &Path) -> Result<Self> {
        Ok(Self(UnixSocketListener::bind(socket_path)?))
    }

    async fn accept(&mut self, policy: &PeerPolicy) -> Result<IpcStream> {
        let (stream, peer) = self.0.accept_verified(policy).await?;
        Ok(IpcStream {
            inner: PlatformStream::Unix(stream),
            peer,
        })
    }
}

#[cfg(unix)]
struct PlatformClient;

#[cfg(unix)]
impl PlatformClient {
    async fn connect(socket_path: &Path) -> Result<IpcStream> {
        let (stream, peer) = connect_verified_unix_socket(socket_path).await?;
        Ok(IpcStream {
            inner: PlatformStream::Unix(stream),
            peer,
        })
    }
}

#[cfg(unix)]
pub(crate) async fn connect_verified_unix_socket(
    socket_path: &Path,
) -> Result<(tokio::net::UnixStream, PeerIdentity)> {
    use std::os::unix::fs::{FileTypeExt as _, MetadataExt as _};

    let meta = std::fs::symlink_metadata(socket_path).map_err(|e| {
        AgentError::Ipc(format!("socket {} unavailable: {e}", socket_path.display()))
    })?;
    if !meta.file_type().is_socket() {
        return Err(AgentError::Ipc(format!(
            "{} is not a Unix domain socket",
            socket_path.display()
        )));
    }
    let my_uid = rustix::process::geteuid().as_raw();
    if meta.uid() != my_uid {
        return Err(AgentError::Unauthorized(format!(
            "socket {} is owned by uid {}, expected {my_uid}",
            socket_path.display(),
            meta.uid()
        )));
    }
    let stream = tokio::net::UnixStream::connect(socket_path)
        .await
        .map_err(|e| AgentError::Ipc(format!("connecting to {}: {e}", socket_path.display())))?;
    let peer = verify_unix_peer(&stream)?;
    Ok((stream, peer))
}

#[cfg(unix)]
pub(crate) fn verify_unix_peer(stream: &tokio::net::UnixStream) -> Result<PeerIdentity> {
    let cred = stream
        .peer_cred()
        .map_err(|e| AgentError::Unauthorized(format!("reading peer credentials: {e}")))?;
    let expected_uid = rustix::process::geteuid().as_raw();
    if cred.uid() != expected_uid {
        return Err(AgentError::Unauthorized(format!(
            "peer uid {} does not match current euid {expected_uid}",
            cred.uid()
        )));
    }
    let pid = cred.pid().and_then(|p| u32::try_from(p).ok());
    let (executable, process_name) = pid.map_or((None, None), inspect_peer_process);
    Ok(PeerIdentity {
        uid: Some(cred.uid()),
        gid: Some(cred.gid()),
        pid,
        executable,
        process_name,
    })
}

#[cfg(unix)]
fn inspect_peer_process(pid: u32) -> (Option<PathBuf>, Option<String>) {
    #[cfg(target_os = "linux")]
    {
        let exe = std::fs::read_link(format!("/proc/{pid}/exe")).ok();
        let comm = std::fs::read_to_string(format!("/proc/{pid}/comm"))
            .ok()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());
        (exe, comm)
    }
    #[cfg(target_os = "macos")]
    {
        let mut cmd = std::process::Command::new("ps");
        cmd.args(["-p", &pid.to_string(), "-o", "comm="]);
        for (k, _) in std::env::vars_os() {
            if dern_core::env_policy::is_dern_var(&k.to_string_lossy()) {
                cmd.env_remove(&k);
            }
        }
        let exe = cmd
            .output()
            .ok()
            .filter(|o| o.status.success())
            .and_then(|o| String::from_utf8(o.stdout).ok())
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);
        let name = exe
            .as_ref()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .map(str::to_owned);
        (exe, name)
    }
    #[cfg(all(unix, not(target_os = "linux"), not(target_os = "macos")))]
    {
        let _ = pid;
        (None, None)
    }
}

#[cfg(windows)]
fn windows_user_sid_tag() -> Result<String> {
    let output = std::process::Command::new("whoami")
        .args(["/user", "/fo", "csv", "/nh"])
        .output()
        .map_err(|e| AgentError::Ipc(format!("querying Windows user SID: {e}")))?;
    if output.status.success() {
        let text = String::from_utf8_lossy(&output.stdout);
        // CSV format: "DOMAIN\user","S-1-5-21-..."
        if let Some((_, sid_part)) = text.trim().rsplit_once(',') {
            let sid = sid_part.trim().trim_matches('"');
            if !sid.is_empty() && sid.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
                return Ok(sid.to_owned());
            }
        }
    }
    let fallback = std::env::var("USERNAME").unwrap_or_else(|_| "user".to_owned());
    let sanitized: String = fallback
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    if sanitized.is_empty() {
        Ok("user".to_owned())
    } else {
        Ok(sanitized)
    }
}

#[cfg(windows)]
fn create_windows_server_instance(
    pipe_name: &Path,
    first: bool,
) -> Result<tokio::net::windows::named_pipe::NamedPipeServer> {
    use tokio::net::windows::named_pipe::{PipeMode, ServerOptions};

    let mut opts = ServerOptions::new();
    opts.pipe_mode(PipeMode::Byte)
        .access_inbound(true)
        .access_outbound(true)
        .reject_remote_clients(true)
        .first_pipe_instance(first);
    opts.create(pipe_name)
        .map_err(|e| AgentError::Ipc(format!("creating named pipe {}: {e}", pipe_name.display())))
}

#[cfg(windows)]
struct PlatformListener {
    pipe_name: PathBuf,
    next_server: tokio::net::windows::named_pipe::NamedPipeServer,
    expected_sid: String,
    handshake_key: Arc<Zeroizing<[u8; pipe_handshake::PIPE_KEY_BYTES]>>,
}

#[cfg(windows)]
impl PlatformListener {
    fn bind(pipe_name: &Path) -> Result<Self> {
        let expected_sid = windows_user_sid_tag()?;
        // Create the pipe first: `first_pipe_instance` fails if anyone else
        // holds the name, so a second agent never replaces a live agent's key.
        let next_server = create_windows_server_instance(pipe_name, true)?;
        let key_path = pipe_handshake::key_path(&pipe_key_directory()?, pipe_name);
        let handshake_key = Arc::new(pipe_handshake::write_fresh_key(&key_path)?);
        Ok(Self {
            pipe_name: pipe_name.to_path_buf(),
            next_server,
            expected_sid,
            handshake_key,
        })
    }

    async fn accept(&mut self, policy: &PeerPolicy) -> Result<IpcStream> {
        self.next_server
            .connect()
            .await
            .map_err(|e| AgentError::Ipc(format!("waiting for named pipe client: {e}")))?;
        let connected = std::mem::replace(
            &mut self.next_server,
            create_windows_server_instance(&self.pipe_name, false)?,
        );
        let peer = PeerIdentity {
            uid: None,
            gid: None,
            pid: None,
            executable: None,
            process_name: Some(self.expected_sid.clone()),
        };
        policy.check(&peer)?;
        Ok(IpcStream {
            inner: PlatformStream::WindowsServer(connected),
            peer,
            pending_server_handshake: Some(Arc::clone(&self.handshake_key)),
        })
    }
}

#[cfg(windows)]
struct PlatformClient;

#[cfg(windows)]
impl PlatformClient {
    async fn connect(pipe_name: &Path) -> Result<IpcStream> {
        use tokio::net::windows::named_pipe::ClientOptions;

        let expected_sid = windows_user_sid_tag()?;
        let key =
            pipe_handshake::read_key(&pipe_handshake::key_path(&pipe_key_directory()?, pipe_name))?;
        let mut client = ClientOptions::new()
            .read(true)
            .write(true)
            .open(pipe_name)
            .map_err(|e| {
                AgentError::Ipc(format!("opening named pipe {}: {e}", pipe_name.display()))
            })?;
        // Anyone can create a pipe with this predictable name, so the server
        // must prove it knows this user's key before any request is sent.
        tokio::time::timeout(
            PIPE_HANDSHAKE_TIMEOUT,
            pipe_handshake::client(&mut client, &key),
        )
        .await
        .map_err(|_| AgentError::Unauthorized("named pipe handshake timed out".into()))??;
        Ok(IpcStream {
            inner: PlatformStream::WindowsClient(client),
            peer: PeerIdentity {
                uid: None,
                gid: None,
                pid: None,
                executable: None,
                process_name: Some(expected_sid),
            },
            pending_server_handshake: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{pipe_handshake, read_ipc_frame, write_ipc_frame};
    use crate::error::AgentError;

    #[tokio::test]
    async fn pipe_handshake_succeeds_when_both_ends_hold_the_key() {
        let key = [7u8; pipe_handshake::PIPE_KEY_BYTES];
        let (mut client_end, mut server_end) = tokio::io::duplex(4096);
        let (client, server) = tokio::join!(
            pipe_handshake::client(&mut client_end, &key),
            pipe_handshake::server(&mut server_end, &key),
        );
        client.unwrap();
        server.unwrap();
    }

    #[tokio::test]
    async fn pipe_handshake_client_refuses_a_squatting_server() {
        let user_key = [7u8; pipe_handshake::PIPE_KEY_BYTES];
        let squatter_key = [9u8; pipe_handshake::PIPE_KEY_BYTES];
        let (mut client_end, mut server_end) = tokio::io::duplex(4096);
        let (client, server) = tokio::join!(
            async {
                let result = pipe_handshake::client(&mut client_end, &user_key).await;
                // Close the pipe as a real client does when it gives up.
                drop(client_end);
                result
            },
            pipe_handshake::server(&mut server_end, &squatter_key),
        );
        assert!(matches!(client, Err(AgentError::Unauthorized(_))));
        // The squatter never receives a client proof, let alone a request.
        assert!(matches!(server, Err(AgentError::Unauthorized(_))));
    }

    #[tokio::test]
    async fn pipe_handshake_server_refuses_a_client_without_the_key() {
        let user_key = [7u8; pipe_handshake::PIPE_KEY_BYTES];
        let (mut client_end, mut server_end) = tokio::io::duplex(4096);
        // A client that skips the server check and guesses its own proof.
        let forged_client = async {
            let nonce = dern_core::encoding::Bytes::from([3u8; pipe_handshake::PIPE_KEY_BYTES]);
            write_ipc_frame(
                &mut client_end,
                &serde_json::json!({
                    "protocol": pipe_handshake::PROTOCOL,
                    "clientNonce": nonce,
                }),
            )
            .await
            .unwrap();
            let _: Option<serde_json::Value> = read_ipc_frame(&mut client_end).await.unwrap();
            let guess = dern_core::encoding::Bytes::from([0u8; 32]);
            write_ipc_frame(
                &mut client_end,
                &serde_json::json!({ "clientProof": guess }),
            )
            .await
            .unwrap();
        };
        let ((), server) = tokio::join!(
            forged_client,
            pipe_handshake::server(&mut server_end, &user_key),
        );
        assert!(matches!(server, Err(AgentError::Unauthorized(_))));
    }

    #[tokio::test]
    async fn pipe_handshake_tells_an_older_client_what_is_wrong() {
        let user_key = [7u8; pipe_handshake::PIPE_KEY_BYTES];
        let (mut client_end, mut server_end) = tokio::io::duplex(4096);
        // A client from before the handshake sends its request at once.
        let older_client = async {
            write_ipc_frame(&mut client_end, &crate::protocol::AgentRequest::Status)
                .await
                .unwrap();
            read_ipc_frame::<_, crate::protocol::AgentResponse>(&mut client_end)
                .await
                .unwrap()
        };
        let (reply, server) = tokio::join!(
            older_client,
            pipe_handshake::server(&mut server_end, &user_key),
        );
        assert!(matches!(server, Err(AgentError::Unauthorized(_))));
        match reply {
            Some(crate::protocol::AgentResponse::Error { code, message }) => {
                assert_eq!(code, crate::error::AgentErrorCode::Unauthorized);
                assert_eq!(message, pipe_handshake::OLDER_CLIENT);
            }
            other => panic!("unexpected reply {other:?}"),
        }
    }

    #[tokio::test]
    async fn pipe_handshake_tells_the_client_when_the_agent_is_older() {
        let user_key = [7u8; pipe_handshake::PIPE_KEY_BYTES];
        // An agent from before the handshake cannot parse the hello as a
        // request: it answers with an error, or hangs up.
        let (mut client_end, mut server_end) = tokio::io::duplex(4096);
        let older_agent = async {
            let _: Option<serde_json::Value> = read_ipc_frame(&mut server_end).await.unwrap();
            write_ipc_frame(
                &mut server_end,
                &crate::protocol::AgentResponse::Error {
                    code: crate::error::AgentErrorCode::InvalidRequest,
                    message: "invalid request".into(),
                },
            )
            .await
            .unwrap();
        };
        let (client, ()) = tokio::join!(
            pipe_handshake::client(&mut client_end, &user_key),
            older_agent,
        );
        match client {
            Err(AgentError::Unauthorized(message)) => {
                assert_eq!(message, pipe_handshake::OLDER_AGENT);
            }
            other => panic!("unexpected result {other:?}"),
        }

        let (mut client_end, mut server_end) = tokio::io::duplex(4096);
        let hanging_up = async {
            let _: Option<serde_json::Value> = read_ipc_frame(&mut server_end).await.unwrap();
            drop(server_end);
        };
        let (client, ()) = tokio::join!(
            pipe_handshake::client(&mut client_end, &user_key),
            hanging_up,
        );
        match client {
            Err(AgentError::Unauthorized(message)) => {
                assert_eq!(message, pipe_handshake::OLDER_AGENT);
            }
            other => panic!("unexpected result {other:?}"),
        }
    }

    #[test]
    fn pipe_key_file_round_trips_and_is_fresh_per_bind() {
        let dir = tempfile::tempdir().unwrap();
        let pipe = std::path::Path::new(r"\\.\pipe\dern-agent-S-1-5-21-1");
        let path = pipe_handshake::key_path(&dir.path().join("agent-pipes"), pipe);
        assert!(pipe_handshake::read_key(&path).is_err());
        let first = pipe_handshake::write_fresh_key(&path).unwrap();
        assert_eq!(*pipe_handshake::read_key(&path).unwrap(), *first);
        let second = pipe_handshake::write_fresh_key(&path).unwrap();
        assert_ne!(*first, *second);
        assert_eq!(*pipe_handshake::read_key(&path).unwrap(), *second);

        std::fs::write(&path, b"short").unwrap();
        assert!(matches!(
            pipe_handshake::read_key(&path),
            Err(AgentError::Unauthorized(_))
        ));
    }
}
