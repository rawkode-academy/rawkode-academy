//! The keyring file: everything secret this device holds, sealed at rest.

use std::collections::BTreeMap;
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};

use argon2::{Algorithm, Argon2, Params, Version};
use dern_core::crypto::{SymmetricKey, random};
use dern_core::device::DeviceState;
use dern_core::encoding::{Bytes, Transcript, sha256};
use dern_core::keys::LocalIdentity;
use dern_core::{Error, Result};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

const V1_KEYRING_VERSION: u32 = 1;
const V2_KEYRING_VERSION: u32 = 2;
const KEYRING_FORMAT_VERSION: u32 = 3;
const LEGACY_AAD: &[u8] = b"dern/v1/keyring";

// 64 MiB, 3 passes, 1 lane: the OWASP-recommended Argon2id baseline.
const DEFAULT_M_COST: u32 = 64 * 1024;
const DEFAULT_T_COST: u32 = 3;
const DEFAULT_P_COST: u32 = 1;

// Bounds checked before running Argon2id on untrusted envelopes.
const MIN_M_COST: u32 = 16 * 1024;
const MAX_M_COST: u32 = 1024 * 1024;
const MIN_T_COST: u32 = 1;
const MAX_T_COST: u32 = 100;
const MIN_P_COST: u32 = 1;
const MAX_P_COST: u32 = 16;
const MIN_SALT_LEN: usize = 16;
const MAX_SALT_LEN: usize = 64;

fn passphrase_aad(
    version: u32,
    scheme: &str,
    salt: &[u8],
    m_cost: u32,
    t_cost: u32,
    p_cost: u32,
) -> Transcript {
    let mut t = Transcript::new("dern/v2/keyring");
    t.append_u64("version", u64::from(version))
        .append_str("scheme", scheme)
        .append("salt", salt)
        .append_u64("m_cost", u64::from(m_cost))
        .append_u64("t_cost", u64::from(t_cost))
        .append_u64("p_cost", u64::from(p_cost));
    t
}

fn device_key_aad(version: u32, scheme: &str) -> Transcript {
    let mut t = Transcript::new("dern/v2/keyring");
    t.append_u64("version", u64::from(version))
        .append_str("scheme", scheme);
    t
}

/// Seals and opens the keyring's contents.
///
/// The passphrase implementation is the default; an OS keychain, Secure
/// Enclave or passkey-PRF implementation can be swapped in.
pub trait KeyProtector: Send + Sync {
    /// Short identifier written into the file, e.g. `argon2id-xchacha20poly1305`.
    fn scheme(&self) -> &'static str;
    /// Encrypts `plaintext`, returning opaque bytes.
    fn seal(&self, plaintext: &[u8]) -> Result<Vec<u8>>;
    /// Decrypts bytes produced by [`KeyProtector::seal`].
    fn open(&self, sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>>;
    /// Decrypts bytes sealed under an explicit keyring file format `version`.
    fn open_version(&self, version: u32, sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
        match version {
            V1_KEYRING_VERSION | V2_KEYRING_VERSION | KEYRING_FORMAT_VERSION => self.open(sealed),
            other => Err(Error::malformed(
                "keyring",
                format!("unsupported keyring version {other}"),
            )),
        }
    }
}

/// Argon2id passphrase protection with XChaCha20-Poly1305.
pub struct PassphraseProtector {
    passphrase: Zeroizing<String>,
}

impl PassphraseProtector {
    /// Uses the given non-empty passphrase.
    pub fn new(passphrase: impl Into<String>) -> Result<Self> {
        let passphrase = Zeroizing::new(passphrase.into());
        if passphrase.is_empty() {
            return Err(Error::Protocol("an empty passphrase is not allowed".into()));
        }
        Ok(Self { passphrase })
    }

    fn derive(&self, salt: &[u8], m_cost: u32, t_cost: u32, p_cost: u32) -> Result<SymmetricKey> {
        if self.passphrase.is_empty() {
            return Err(Error::Protocol("an empty passphrase is not allowed".into()));
        }
        let params =
            Params::new(m_cost, t_cost, p_cost, Some(32)).map_err(|e| Error::port("argon2", e))?;
        let mut out = Zeroizing::new([0u8; 32]);
        Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
            .hash_password_into(self.passphrase.as_bytes(), salt, out.as_mut())
            .map_err(|e| Error::port("argon2", e))?;
        Ok(SymmetricKey::from_bytes(*out))
    }
}

#[derive(Deserialize)]
struct LegacyEnvelope {
    salt: Bytes,
    nonce: Bytes,
    ct: Bytes,
}

#[derive(Serialize, Deserialize)]
struct Envelope {
    salt: Bytes,
    m_cost: u32,
    t_cost: u32,
    p_cost: u32,
    nonce: Bytes,
    ct: Bytes,
}

fn validate_argon2_params(salt_len: usize, m_cost: u32, t_cost: u32, p_cost: u32) -> Result<()> {
    if !(MIN_SALT_LEN..=MAX_SALT_LEN).contains(&salt_len) {
        return Err(Error::malformed("keyring", "invalid Argon2 salt length"));
    }
    if !(MIN_M_COST..=MAX_M_COST).contains(&m_cost)
        || !(MIN_T_COST..=MAX_T_COST).contains(&t_cost)
        || !(MIN_P_COST..=MAX_P_COST).contains(&p_cost)
    {
        return Err(Error::malformed(
            "keyring",
            "Argon2id parameters out of allowed range",
        ));
    }
    Ok(())
}

impl KeyProtector for PassphraseProtector {
    fn scheme(&self) -> &'static str {
        "argon2id-xchacha20poly1305"
    }

    fn seal(&self, plaintext: &[u8]) -> Result<Vec<u8>> {
        let salt: [u8; 16] = random();
        let aad = passphrase_aad(
            KEYRING_FORMAT_VERSION,
            self.scheme(),
            &salt,
            DEFAULT_M_COST,
            DEFAULT_T_COST,
            DEFAULT_P_COST,
        );
        let key = self.derive(&salt, DEFAULT_M_COST, DEFAULT_T_COST, DEFAULT_P_COST)?;
        let (nonce, ct) = key.seal(aad.as_bytes(), plaintext);
        Ok(serde_json::to_vec(&Envelope {
            salt: Bytes::from(salt),
            m_cost: DEFAULT_M_COST,
            t_cost: DEFAULT_T_COST,
            p_cost: DEFAULT_P_COST,
            nonce,
            ct,
        })
        .expect("serializes"))
    }

    fn open(&self, sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
        self.open_version(KEYRING_FORMAT_VERSION, sealed)
    }

    fn open_version(&self, version: u32, sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
        match version {
            V1_KEYRING_VERSION => {
                let env: LegacyEnvelope =
                    serde_json::from_slice(sealed).map_err(|e| Error::malformed("keyring", e))?;
                validate_argon2_params(
                    env.salt.as_slice().len(),
                    DEFAULT_M_COST,
                    DEFAULT_T_COST,
                    DEFAULT_P_COST,
                )?;
                let key = self.derive(
                    env.salt.as_slice(),
                    DEFAULT_M_COST,
                    DEFAULT_T_COST,
                    DEFAULT_P_COST,
                )?;
                key.open(
                    "keyring (wrong passphrase?)",
                    &env.nonce,
                    LEGACY_AAD,
                    env.ct.as_slice(),
                )
            }
            V2_KEYRING_VERSION | KEYRING_FORMAT_VERSION => {
                let env: Envelope =
                    serde_json::from_slice(sealed).map_err(|e| Error::malformed("keyring", e))?;
                validate_argon2_params(
                    env.salt.as_slice().len(),
                    env.m_cost,
                    env.t_cost,
                    env.p_cost,
                )?;
                let aad = passphrase_aad(
                    version,
                    self.scheme(),
                    env.salt.as_slice(),
                    env.m_cost,
                    env.t_cost,
                    env.p_cost,
                );
                let key = self.derive(env.salt.as_slice(), env.m_cost, env.t_cost, env.p_cost)?;
                key.open(
                    "keyring (wrong passphrase?)",
                    &env.nonce,
                    aad.as_bytes(),
                    env.ct.as_slice(),
                )
            }
            other => Err(Error::malformed(
                "keyring",
                format!("unsupported keyring version {other}"),
            )),
        }
    }
}

/// Protection by a 32-byte key that something outside Dern keeps, such as
/// a key wrapped by the Android Keystore and released only after a
/// biometric check. No stretching: the key is already random.
pub struct DeviceKeyProtector {
    key: SymmetricKey,
}

impl DeviceKeyProtector {
    /// Uses the given key.
    #[must_use]
    pub fn new(key: [u8; 32]) -> Self {
        Self {
            key: SymmetricKey::from_bytes(key),
        }
    }
}

#[derive(Serialize, Deserialize)]
struct KeyEnvelope {
    nonce: Bytes,
    ct: Bytes,
}

impl KeyProtector for DeviceKeyProtector {
    fn scheme(&self) -> &'static str {
        "device-key-xchacha20poly1305"
    }

    fn seal(&self, plaintext: &[u8]) -> Result<Vec<u8>> {
        let aad = device_key_aad(KEYRING_FORMAT_VERSION, self.scheme());
        let (nonce, ct) = self.key.seal(aad.as_bytes(), plaintext);
        Ok(serde_json::to_vec(&KeyEnvelope { nonce, ct }).expect("serializes"))
    }

    fn open(&self, sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
        self.open_version(KEYRING_FORMAT_VERSION, sealed)
    }

    fn open_version(&self, version: u32, sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
        let env: KeyEnvelope =
            serde_json::from_slice(sealed).map_err(|e| Error::malformed("keyring", e))?;
        let aad = match version {
            V1_KEYRING_VERSION => LEGACY_AAD.to_vec(),
            V2_KEYRING_VERSION | KEYRING_FORMAT_VERSION => {
                device_key_aad(version, self.scheme()).as_bytes().to_vec()
            }
            other => {
                return Err(Error::malformed(
                    "keyring",
                    format!("unsupported keyring version {other}"),
                ));
            }
        };
        self.key.open(
            "keyring (wrong device key?)",
            &env.nonce,
            &aad,
            env.ct.as_slice(),
        )
    }
}

/// Either protector, chosen at run time.
pub enum AnyProtector {
    /// A passphrase.
    Passphrase(PassphraseProtector),
    /// A key kept outside Dern.
    DeviceKey(DeviceKeyProtector),
}

impl KeyProtector for AnyProtector {
    fn scheme(&self) -> &'static str {
        match self {
            Self::Passphrase(p) => p.scheme(),
            Self::DeviceKey(p) => p.scheme(),
        }
    }

    fn seal(&self, plaintext: &[u8]) -> Result<Vec<u8>> {
        match self {
            Self::Passphrase(p) => p.seal(plaintext),
            Self::DeviceKey(p) => p.seal(plaintext),
        }
    }

    fn open(&self, sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
        match self {
            Self::Passphrase(p) => p.open(sealed),
            Self::DeviceKey(p) => p.open(sealed),
        }
    }

    fn open_version(&self, version: u32, sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
        match self {
            Self::Passphrase(p) => p.open_version(version, sealed),
            Self::DeviceKey(p) => p.open_version(version, sealed),
        }
    }
}

fn lock_path(path: &Path) -> PathBuf {
    let mut os = path.as_os_str().to_owned();
    os.push(".lock");
    PathBuf::from(os)
}

fn reject_symlink(path: &Path) -> Result<()> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => Err(Error::port(
            "keyring",
            std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "refusing to follow symlink at keyring path",
            ),
        )),
        Ok(_) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(Error::port("keyring", e)),
    }
}

#[cfg(unix)]
fn open_private_dir(dir: &Path) -> Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt as _;
    let flags = (rustix::fs::OFlags::DIRECTORY | rustix::fs::OFlags::NOFOLLOW)
        .bits()
        .cast_signed();
    std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(flags)
        .open(dir)
        .map_err(|e| Error::port("keyring", e))
}

fn read_no_follow(path: &Path) -> Result<Option<Vec<u8>>> {
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        opts.custom_flags(rustix::fs::OFlags::NOFOLLOW.bits().cast_signed());
    }
    let mut file = match opts.open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(Error::port("keyring", e)),
    };
    let mut raw = Vec::new();
    file.read_to_end(&mut raw)
        .map_err(|e| Error::port("keyring", e))?;
    Ok(Some(raw))
}

fn ensure_private_dir(dir: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt as _, PermissionsExt as _};
        reject_symlink(dir)?;
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true).mode(0o700);
        builder.create(dir).map_err(|e| Error::port("keyring", e))?;
        let dir_file = open_private_dir(dir)?;
        dir_file
            .set_permissions(std::fs::Permissions::from_mode(0o700))
            .map_err(|e| Error::port("keyring", e))?;
    }
    #[cfg(not(unix))]
    {
        std::fs::create_dir_all(dir).map_err(|e| Error::port("keyring", e))?;
    }
    Ok(())
}

fn open_lock_file(path: &Path) -> Result<fd_lock::RwLock<std::fs::File>> {
    let lock = lock_path(path);
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true).write(true).create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        opts.mode(0o600);
        opts.custom_flags(rustix::fs::OFlags::NOFOLLOW.bits().cast_signed());
    }
    let file = opts.open(&lock).map_err(|e| Error::port("keyring", e))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        file.set_permissions(std::fs::Permissions::from_mode(0o600))
            .map_err(|e| Error::port("keyring", e))?;
    }
    Ok(fd_lock::RwLock::new(file))
}

/// The scheme a keyring file is sealed with, or `None` if there is no file,
/// so a client can ask for the right secret.
pub fn sealed_scheme(path: &Path) -> Result<Option<String>> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => {
            return Err(Error::port(
                "keyring",
                std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "refusing to follow symlink at keyring path",
                ),
            ));
        }
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(Error::port("keyring", e)),
    }
    let lock = open_lock_file(path)?;
    let _guard = lock.read().map_err(|e| Error::port("keyring", e))?;
    match read_no_follow(path)? {
        Some(raw) => {
            let file: FileWire =
                serde_json::from_slice(&raw).map_err(|e| Error::malformed("keyring", e))?;
            if !matches!(
                file.version,
                V1_KEYRING_VERSION | V2_KEYRING_VERSION | KEYRING_FORMAT_VERSION
            ) {
                return Err(Error::malformed(
                    "keyring",
                    format!("unsupported keyring version {}", file.version),
                ));
            }
            Ok(Some(file.scheme))
        }
        None => Ok(None),
    }
}

fn zeroize_identity(identity: &mut Option<LocalIdentity>) {
    if let Some(id) = identity {
        id.did.zeroize();
        id.name.zeroize();
    }
    *identity = None;
}

fn zeroize_device_state(state: &mut DeviceState) {
    match state {
        DeviceState::Active { did, device } | DeviceState::Revoked { did, device } => {
            did.zeroize();
            device.0.zeroize();
        }
        DeviceState::Fresh | DeviceState::Pairing => {}
    }
    *state = DeviceState::Fresh;
}

fn identity_digest(identity: Option<&LocalIdentity>) -> [u8; 32] {
    match identity {
        Some(id) => {
            let bytes = id.to_secret_json();
            sha256(&bytes)
        }
        None => [0u8; 32],
    }
}

fn state_digest(state: &DeviceState) -> [u8; 32] {
    let bytes = serde_json::to_vec(state).expect("device state serializes");
    sha256(&bytes)
}

fn session_digest(session: Option<&SessionConfig>) -> [u8; 32] {
    match session {
        Some(s) => {
            let bytes = Zeroizing::new(serde_json::to_vec(s).expect("session serializes"));
            sha256(&bytes)
        }
        None => [0u8; 32],
    }
}

#[derive(Clone, PartialEq, Eq, Default, Zeroize)]
struct SyncShadow {
    identity: [u8; 32],
    state: [u8; 32],
    session: [u8; 32],
    active_did: Option<String>,
}

impl SyncShadow {
    fn of(
        identity: Option<&LocalIdentity>,
        state: &DeviceState,
        session: Option<&SessionConfig>,
        active_did: Option<&str>,
    ) -> Self {
        Self {
            identity: identity_digest(identity),
            state: state_digest(state),
            session: session_digest(session),
            active_did: active_did.map(str::to_owned),
        }
    }
}

fn default_profile_label(session: Option<&SessionConfig>, is_first: bool) -> String {
    session
        .map(|s| s.identifier.as_str())
        .filter(|s| !s.is_empty())
        .map_or_else(
            || {
                if is_first {
                    "Personal".to_owned()
                } else {
                    "Account".to_owned()
                }
            },
            str::to_owned,
        )
}

fn validate_profile(key_did: Option<&str>, profile: &AccountProfile) -> Result<()> {
    if profile.did.is_empty() {
        return Err(Error::malformed(
            "account profile",
            "profile DID must not be empty",
        ));
    }
    if let Some(expected) = key_did
        && expected != profile.did
    {
        return Err(Error::malformed(
            "account profile",
            format!("profile key {expected} does not match DID {}", profile.did),
        ));
    }
    if let Some(id) = &profile.identity
        && id.did != profile.did
    {
        return Err(Error::Protocol(format!(
            "profile identity DID {} does not match profile DID {}",
            id.did, profile.did
        )));
    }
    match &profile.state {
        DeviceState::Active { did, .. } | DeviceState::Revoked { did, .. }
            if did != &profile.did =>
        {
            Err(Error::Protocol(format!(
                "profile device state DID {did} does not match profile DID {}",
                profile.did
            )))
        }
        _ => Ok(()),
    }
}

/// One `ATProto` account profile held inside a multi-account keyring.
#[derive(Clone)]
pub struct AccountProfile {
    /// Human-readable label for this profile (e.g. `"Personal"`, `"Work"`, `"Family"`).
    pub label: String,
    /// Account DID (`did:plc:...` or `did:web:...`).
    pub did: String,
    /// This device's identity for this account; absent until initialised or paired.
    pub identity: Option<LocalIdentity>,
    /// Lifecycle state of this device on this account.
    pub state: DeviceState,
    /// How this device signs in to this account's PDS.
    pub session: Option<SessionConfig>,
}

impl AccountProfile {
    /// Creates an [`AccountProfile`] for `did` with display `label`.
    #[must_use]
    pub fn new(
        label: impl Into<String>,
        did: impl Into<String>,
        identity: Option<LocalIdentity>,
        state: DeviceState,
        session: Option<SessionConfig>,
    ) -> Self {
        Self {
            label: label.into(),
            did: did.into(),
            identity,
            state,
            session,
        }
    }

    /// Updates this profile's display label.
    #[must_use]
    pub fn with_label(mut self, label: impl Into<String>) -> Self {
        self.label = label.into();
        self
    }
}

impl std::fmt::Debug for AccountProfile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AccountProfile")
            .field("label", &self.label)
            .field("did", &self.did)
            .field(
                "device",
                &self.identity.as_ref().map(|i| i.device.id().to_string()),
            )
            .field("state", &self.state)
            .field("session", &self.session)
            .finish()
    }
}

impl Zeroize for AccountProfile {
    fn zeroize(&mut self) {
        self.label.zeroize();
        self.did.zeroize();
        zeroize_identity(&mut self.identity);
        zeroize_device_state(&mut self.state);
        self.session.zeroize();
        self.session = None;
    }
}

impl Drop for AccountProfile {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl ZeroizeOnDrop for AccountProfile {}

/// What the keyring holds: a shared database encryption key and one or more
/// `ATProto` account profiles.
#[derive(Clone)]
pub struct KeyringContents {
    /// Active profile's device identity; absent until initialised or paired.
    pub identity: Option<LocalIdentity>,
    /// Active profile's lifecycle state.
    pub state: DeviceState,
    /// Key of the local Turso database.
    pub db_key: SymmetricKey,
    /// Active profile's PDS session configuration.
    pub session: Option<SessionConfig>,
    /// Enrolled (or in-progress) `ATProto` account profiles keyed by DID.
    pub profiles: BTreeMap<String, AccountProfile>,
    /// DID of the currently active profile in [`Self::profiles`].
    pub active_did: Option<String>,
    /// The device's session policy, sealed here so nobody can change it
    /// while the keyring is locked. `None` until a client sets one; a
    /// keyring written before the field existed opens with `None`.
    ///
    /// A binary older than this field does not know it, so if one re-saves
    /// the keyring the policy is dropped and the client falls back to its
    /// default (300 s idle unless the app passes another). That loosens a
    /// policy the user had tightened below the default: it fails open, not
    /// closed. It needs a downgrade to an older binary on the same home,
    /// which app stores refuse; the policy is never looser than the
    /// `dern-session` limits whatever happens.
    pub session_policy: Option<StoredSessionPolicy>,
    /// The public half of this device's presence key: an auth-bound P-256
    /// key in the Android Keystore or the Secure Enclave, as an uncompressed
    /// SEC1 point. A re-authentication proof is a signature by it, which the
    /// platform releases only after a fresh biometric or device-credential
    /// check. Sealed here, so enrolling or replacing it needs the unlock
    /// secret. `None` until enrolled; a keyring written before the field
    /// existed opens with `None`, and an older binary that re-saves the
    /// keyring drops it, which fails closed: re-authentication then needs
    /// the passphrase until the key is enrolled again.
    pub presence_public_key: Option<Vec<u8>>,
    /// Whether the user opted in to website icons, which send the hosts of
    /// item URL bindings to the icon service. Off by default, and sealed
    /// here so nobody can turn it on while the keyring is locked; a keyring
    /// written before the field existed opens with it off.
    pub website_icons: bool,
    /// The user's choice for Watchtower's online breach check, which sends
    /// a five-character SHA-1 prefix of each audited password, and this
    /// device's address, to Have I Been Pwned. `None` until the user
    /// chooses, which `dern-session` reads as its default (off). Sealed
    /// here, per device, so nobody can turn it on while the keyring is
    /// locked; a keyring written before the field existed opens with
    /// `None`, and an older binary that re-saves the keyring drops it,
    /// which falls back to the default.
    pub watchtower_breach_check: Option<bool>,
    /// Apps on this phone the user trusts to name the website they show
    /// for autofill, beside `dern-session`'s built-in browsers. Sealed
    /// here, per device, so nobody can add one while the keyring is locked
    /// and none arrives by sync. A keyring written before the field
    /// existed opens with none, and an older binary that re-saves the
    /// keyring drops them, which trusts fewer apps.
    pub trusted_apps: Vec<StoredTrustedApp>,
    /// Last synchronized digests so direct field mutations and profile mutations
    /// stay consistent without breaking existing single-account callers.
    sync_state: SyncShadow,
}

/// A session policy as the keyring stores it: the idle timeout and the
/// background grace, in seconds. The keyring only keeps the numbers;
/// `dern-session` clamps them to its limits whenever it reads them, so a
/// tampered or out-of-range value can never loosen the policy past them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredSessionPolicy {
    /// How long a session may stay unlocked without use, in seconds.
    pub idle_ttl_secs: u64,
    /// How long the app may stay unlocked in the background, in seconds.
    pub background_grace_secs: u64,
}

/// An app the user trusts to name the website it shows, as the keyring
/// stores it. `dern-session` applies its rules whenever it reads one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredTrustedApp {
    /// The app's Android package name.
    pub package: String,
    /// The SHA-256 digest of its signing certificate when the user chose
    /// it, in hex.
    pub cert_sha256: String,
}

impl std::fmt::Debug for KeyringContents {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KeyringContents")
            .field("active_did", &self.active_did)
            .field("state", &self.state)
            .field("profiles", &self.profiles)
            .field("has_session", &self.session.is_some())
            .finish_non_exhaustive()
    }
}

impl Zeroize for KeyringContents {
    fn zeroize(&mut self) {
        zeroize_identity(&mut self.identity);
        zeroize_device_state(&mut self.state);
        self.db_key.zeroize();
        self.session.zeroize();
        self.session = None;
        while let Some((mut did, mut profile)) = self.profiles.pop_first() {
            did.zeroize();
            profile.zeroize();
        }
        self.active_did.zeroize();
        self.active_did = None;
        self.session_policy = None;
        self.presence_public_key = None;
        self.website_icons = false;
        self.watchtower_breach_check = None;
        self.trusted_apps.clear();
        self.sync_state.zeroize();
    }
}

impl KeyringContents {
    /// Creates fresh, empty keyring contents with a newly generated database key.
    #[must_use]
    pub fn fresh() -> Self {
        let state = DeviceState::Fresh;
        let sync_state = SyncShadow::of(None, &state, None, None);
        Self {
            identity: None,
            state,
            db_key: SymmetricKey::generate(),
            session: None,
            profiles: BTreeMap::new(),
            active_did: None,
            session_policy: None,
            presence_public_key: None,
            website_icons: false,
            watchtower_breach_check: None,
            trusted_apps: Vec::new(),
            sync_state,
        }
    }

    /// All stored account profiles, keyed by DID.
    #[must_use]
    pub fn profiles(&self) -> &BTreeMap<String, AccountProfile> {
        &self.profiles
    }

    /// Returns the profile for `did`, if present.
    #[must_use]
    pub fn profile(&self, did: &str) -> Option<&AccountProfile> {
        self.profiles.get(did)
    }

    /// The currently active account profile, if one is selected.
    #[must_use]
    pub fn active_profile(&self) -> Option<&AccountProfile> {
        self.active_did
            .as_deref()
            .and_then(|did| self.profiles.get(did))
    }

    /// Mutable reference to the currently active account profile, after syncing
    /// any direct mutations made to [`Self::identity`], [`Self::state`], or
    /// [`Self::session`].
    pub fn active_profile_mut(&mut self) -> Option<&mut AccountProfile> {
        self.reconcile();
        let did = self.active_did.as_deref()?;
        self.profiles.get_mut(did)
    }

    /// Adds (or updates) an account profile keyed by its DID.
    ///
    /// If no profile is active yet (or the added profile shares [`Self::active_did`]),
    /// it becomes active and populates the top-level compatibility fields.
    pub fn add_profile(&mut self, profile: AccountProfile) -> Result<()> {
        self.reconcile();
        validate_profile(None, &profile)?;
        let did = profile.did.clone();
        let activate = self.active_did.is_none() || self.active_did.as_deref() == Some(&did);
        self.profiles.insert(did.clone(), profile);
        if activate {
            self.load_active_fields(&did);
        }
        Ok(())
    }

    /// Removes the profile for `did`, returning it if it existed.
    ///
    /// If `did` was active, switches to the first remaining profile (if any) or
    /// resets the top-level fields to [`DeviceState::Fresh`].
    pub fn remove_profile(&mut self, did: &str) -> Option<AccountProfile> {
        self.reconcile();
        let removed = self.profiles.remove(did)?;
        if self.active_did.as_deref() == Some(did) {
            if let Some(next_did) = self.profiles.keys().next().cloned() {
                self.load_active_fields(&next_did);
            } else {
                self.active_did = None;
                zeroize_identity(&mut self.identity);
                zeroize_device_state(&mut self.state);
                self.session.zeroize();
                self.session = None;
                self.refresh_shadow();
            }
        }
        Some(removed)
    }

    /// Switches the active profile to `did`, updating [`Self::active_did`],
    /// [`Self::identity`], [`Self::state`], and [`Self::session`].
    pub fn switch_profile(&mut self, did: &str) -> Result<&AccountProfile> {
        self.reconcile();
        if !self.profiles.contains_key(did) {
            return Err(Error::NotFound(format!("account profile {did}")));
        }
        self.load_active_fields(did);
        Ok(self.profiles.get(did).expect("checked present"))
    }

    /// Synchronizes top-level compatibility fields (`identity`, `state`,
    /// `session`) with the active profile in `profiles`.
    pub fn sync_active_profile(&mut self) {
        self.reconcile();
    }

    fn refresh_shadow(&mut self) {
        self.sync_state = SyncShadow::of(
            self.identity.as_ref(),
            &self.state,
            self.session.as_ref(),
            self.active_did.as_deref(),
        );
    }

    fn load_active_fields(&mut self, did: &str) {
        let profile = self.profiles.get(did).expect("profile exists");
        self.active_did = Some(did.to_owned());
        self.identity.clone_from(&profile.identity);
        self.state.clone_from(&profile.state);
        self.session.clone_from(&profile.session);
        self.refresh_shadow();
    }

    fn apply_direct_fields(&mut self, id_changed: bool, state_changed: bool, sess_changed: bool) {
        if id_changed {
            if let Some(id) = self.identity.clone() {
                let did = id.did.clone();
                if let Some(profile) = self.profiles.get_mut(&did) {
                    profile.identity = Some(id);
                    profile.state.clone_from(&self.state);
                    profile.session.clone_from(&self.session);
                } else {
                    let label =
                        default_profile_label(self.session.as_ref(), self.profiles.is_empty());
                    self.profiles.insert(
                        did.clone(),
                        AccountProfile::new(
                            label,
                            did.clone(),
                            Some(id),
                            self.state.clone(),
                            self.session.clone(),
                        ),
                    );
                }
                self.active_did = Some(did);
                return;
            }
            if let Some(did) = self.active_did.as_deref()
                && let Some(profile) = self.profiles.get_mut(did)
            {
                profile.identity = None;
                profile.state.clone_from(&self.state);
                profile.session.clone_from(&self.session);
            }
            return;
        }
        if let Some(did) = self.active_did.as_deref()
            && let Some(profile) = self.profiles.get_mut(did)
        {
            if state_changed {
                profile.state.clone_from(&self.state);
            }
            if sess_changed {
                profile.session.clone_from(&self.session);
            }
        }
    }

    fn reconcile(&mut self) {
        let cur_id = identity_digest(self.identity.as_ref());
        let cur_state = state_digest(&self.state);
        let cur_sess = session_digest(self.session.as_ref());
        let id_changed = cur_id != self.sync_state.identity;
        let state_changed = cur_state != self.sync_state.state;
        let sess_changed = cur_sess != self.sync_state.session;
        let active_changed = self.active_did != self.sync_state.active_did;

        if active_changed {
            // Flush any direct field changes made before changing `active_did`.
            if let Some(prev_did) = self.sync_state.active_did.clone()
                && let Some(prev) = self.profiles.get_mut(&prev_did)
            {
                if id_changed && self.identity.as_ref().is_none_or(|id| id.did == prev_did) {
                    prev.identity.clone_from(&self.identity);
                }
                if state_changed {
                    prev.state.clone_from(&self.state);
                }
                if sess_changed {
                    prev.session.clone_from(&self.session);
                }
            }
            if let Some(new_did) = self.active_did.clone()
                && let Some(next) = self.profiles.get(&new_did)
            {
                let direct_matches_new =
                    id_changed && self.identity.as_ref().is_some_and(|id| id.did == new_did);
                if direct_matches_new {
                    self.apply_direct_fields(true, state_changed, sess_changed);
                } else {
                    self.identity.clone_from(&next.identity);
                    self.state.clone_from(&next.state);
                    self.session.clone_from(&next.session);
                }
            } else if self.active_did.is_none() && !id_changed && !state_changed && !sess_changed {
                zeroize_identity(&mut self.identity);
                zeroize_device_state(&mut self.state);
                self.session.zeroize();
                self.session = None;
            }
            self.refresh_shadow();
            return;
        }

        if id_changed || state_changed || sess_changed {
            self.apply_direct_fields(id_changed, state_changed, sess_changed);
        }

        if let Some(did) = self.active_did.as_deref()
            && let Some(profile) = self.profiles.get(did)
        {
            if !id_changed && identity_digest(profile.identity.as_ref()) != self.sync_state.identity
            {
                self.identity.clone_from(&profile.identity);
            }
            if !state_changed && state_digest(&profile.state) != self.sync_state.state {
                self.state.clone_from(&profile.state);
            }
            if !sess_changed && session_digest(profile.session.as_ref()) != self.sync_state.session
            {
                self.session.clone_from(&profile.session);
            }
        }
        self.refresh_shadow();
    }
}

/// How this device signs in to its PDS.
#[derive(Clone, Serialize, Deserialize, Zeroize, ZeroizeOnDrop)]
pub struct SessionConfig {
    /// PDS base URL.
    pub pds: String,
    /// Handle or DID to sign in as.
    pub identifier: String,
    /// Account password, for test networks; empty when signed in with OAuth.
    #[serde(default)]
    pub password: String,
    /// PLC directory URL.
    pub plc: String,
    /// The OAuth grant, when signed in with OAuth.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oauth: Option<OAuthSession>,
}

impl std::fmt::Debug for SessionConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SessionConfig")
            .field("pds", &self.pds)
            .field("identifier", &self.identifier)
            .field("plc", &self.plc)
            .field("oauth", &self.oauth.is_some())
            .finish_non_exhaustive()
    }
}

/// A stored OAuth grant: the refresh token and the DPoP key it is bound to.
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq, Zeroize, ZeroizeOnDrop)]
pub struct OAuthSession {
    /// The signed-in account.
    pub did: String,
    /// The account's PDS.
    pub pds: String,
    /// The authorization server that issued the grant.
    pub issuer: String,
    /// Its token endpoint.
    pub token_endpoint: String,
    /// The client ID the grant was issued to.
    pub client_id: String,
    /// The DPoP private key, base64url.
    pub dpop_key: String,
    /// The current, single-use refresh token.
    pub refresh_token: String,
    /// The authorization server's RFC 7009 revocation endpoint, if known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revocation_endpoint: Option<String>,
    /// The current short-lived access token, if cached.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub access_token: Option<String>,
    /// Unix timestamp (seconds) when `access_token` expires.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<u64>,
}

impl std::fmt::Debug for OAuthSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OAuthSession")
            .field("did", &self.did)
            .field("issuer", &self.issuer)
            .finish_non_exhaustive()
    }
}

struct SecretBytes(Zeroizing<Vec<u8>>);

impl Serialize for SecretBytes {
    fn serialize<S: Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        let encoded = Zeroizing::new(dern_core::encoding::b64(&self.0));
        s.serialize_str(&encoded)
    }
}

impl<'de> Deserialize<'de> for SecretBytes {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        let encoded = Zeroizing::new(String::deserialize(d)?);
        dern_core::encoding::unb64(&encoded)
            .map(|v| Self(Zeroizing::new(v)))
            .map_err(serde::de::Error::custom)
    }
}

#[derive(Serialize, Deserialize)]
struct ContentsWireV2 {
    identity: Option<SecretBytes>,
    state: DeviceState,
    db_key: SecretBytes,
    session: Option<SessionConfig>,
}

impl Drop for ContentsWireV2 {
    fn drop(&mut self) {
        zeroize_device_state(&mut self.state);
    }
}

#[derive(Serialize, Deserialize)]
struct AccountProfileWire {
    label: String,
    did: String,
    identity: Option<SecretBytes>,
    state: DeviceState,
    session: Option<SessionConfig>,
}

impl Drop for AccountProfileWire {
    fn drop(&mut self) {
        self.label.zeroize();
        self.did.zeroize();
        zeroize_device_state(&mut self.state);
    }
}

#[derive(Serialize, Deserialize)]
struct ContentsWireV3 {
    db_key: SecretBytes,
    profiles: BTreeMap<String, AccountProfileWire>,
    active_did: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    unassigned_identity: Option<SecretBytes>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    unassigned_state: Option<DeviceState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    unassigned_session: Option<SessionConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    session_policy: Option<StoredSessionPolicy>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    presence_public_key: Option<Vec<u8>>,
    #[serde(default, skip_serializing_if = "is_false")]
    website_icons: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    watchtower_breach_check: Option<bool>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    trusted_apps: Vec<StoredTrustedApp>,
}

#[allow(clippy::trivially_copy_pass_by_ref)] // serde passes a reference.
fn is_false(value: &bool) -> bool {
    !*value
}

impl Drop for ContentsWireV3 {
    fn drop(&mut self) {
        self.active_did.zeroize();
        if let Some(s) = &mut self.unassigned_state {
            zeroize_device_state(s);
        }
    }
}

#[derive(Serialize, Deserialize)]
struct FileWire {
    version: u32,
    scheme: String,
    sealed: Bytes,
}

/// The keyring file on disk.
pub struct Keyring<P> {
    path: PathBuf,
    protector: P,
}

impl<P: KeyProtector> Keyring<P> {
    /// A keyring at `path`, protected by `protector`.
    pub fn new(path: impl Into<PathBuf>, protector: P) -> Self {
        Self {
            path: path.into(),
            protector,
        }
    }

    /// Where the keyring lives.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Loads the keyring under a shared advisory lock, or returns fresh
    /// contents if the file is absent.
    pub fn load(&self) -> Result<KeyringContents> {
        let dir = self.path.parent().filter(|p| !p.as_os_str().is_empty());
        if !self.path.exists() && dir.is_some_and(|d| !d.exists()) {
            return Ok(KeyringContents::fresh());
        }
        if let Some(d) = dir {
            ensure_private_dir(d)?;
        }
        let lock = open_lock_file(&self.path)?;
        let _guard = lock.read().map_err(|e| Error::port("keyring", e))?;
        self.load_unlocked()
    }

    /// Seals and writes the keyring atomically under an exclusive advisory
    /// lock, readable only by the owner.
    pub fn save(&self, contents: &KeyringContents) -> Result<()> {
        if let Some(dir) = self.path.parent().filter(|p| !p.as_os_str().is_empty()) {
            ensure_private_dir(dir)?;
        }
        let mut lock = open_lock_file(&self.path)?;
        let _guard = lock.write().map_err(|e| Error::port("keyring", e))?;
        save_unlocked(&self.path, &self.protector, contents)
    }

    /// Atomically loads, updates via `f`, and saves the keyring under an
    /// exclusive cross-process advisory lock.
    pub fn update<T>(&self, f: impl FnOnce(&mut KeyringContents) -> Result<T>) -> Result<T> {
        if let Some(dir) = self.path.parent().filter(|p| !p.as_os_str().is_empty()) {
            ensure_private_dir(dir)?;
        }
        let mut lock = open_lock_file(&self.path)?;
        let _guard = lock.write().map_err(|e| Error::port("keyring", e))?;
        let mut contents = self.load_unlocked()?;
        let out = f(&mut contents)?;
        save_unlocked(&self.path, &self.protector, &contents)?;
        Ok(out)
    }

    /// Atomically loads, inspects via `f`, and saves only if `f` returns
    /// `Ok(Some(_))`, under an exclusive cross-process advisory lock.
    pub fn try_update<T>(
        &self,
        f: impl FnOnce(&mut KeyringContents) -> Result<Option<T>>,
    ) -> Result<Option<T>> {
        if let Some(dir) = self.path.parent().filter(|p| !p.as_os_str().is_empty()) {
            ensure_private_dir(dir)?;
        }
        let mut lock = open_lock_file(&self.path)?;
        let _guard = lock.write().map_err(|e| Error::port("keyring", e))?;
        let mut contents = self.load_unlocked()?;
        let out = f(&mut contents)?;
        if out.is_some() {
            save_unlocked(&self.path, &self.protector, &contents)?;
        }
        Ok(out)
    }

    /// Atomically loads the keyring under `self`'s protector, applies `f`, and
    /// re-seals it under `new_protector`, holding the exclusive advisory lock
    /// across the whole read-modify-write.
    pub fn rekey<P2: KeyProtector, T>(
        &self,
        new_protector: &P2,
        f: impl FnOnce(&mut KeyringContents) -> Result<T>,
    ) -> Result<T> {
        if let Some(dir) = self.path.parent().filter(|p| !p.as_os_str().is_empty()) {
            ensure_private_dir(dir)?;
        }
        let mut lock = open_lock_file(&self.path)?;
        let _guard = lock.write().map_err(|e| Error::port("keyring", e))?;
        let mut contents = self.load_unlocked()?;
        let out = f(&mut contents)?;
        save_unlocked(&self.path, new_protector, &contents)?;
        Ok(out)
    }

    fn load_unlocked(&self) -> Result<KeyringContents> {
        let Some(raw) = read_no_follow(&self.path)? else {
            return Ok(KeyringContents::fresh());
        };
        open_keyring_bytes(&raw, &self.protector)
    }
}

fn parse_db_key(raw: &SecretBytes) -> Result<SymmetricKey> {
    let mut db_key_arr = Zeroizing::new([0u8; 32]);
    let db_slice = raw.0.as_slice();
    if db_slice.len() != 32 {
        return Err(Error::malformed(
            "db key",
            format!("expected 32 bytes, got {}", db_slice.len()),
        ));
    }
    db_key_arr.copy_from_slice(db_slice);
    Ok(SymmetricKey::from_bytes(*db_key_arr))
}

fn decode_v1_v2_contents(plain: &[u8]) -> Result<KeyringContents> {
    let wire: ContentsWireV2 =
        serde_json::from_slice(plain).map_err(|e| Error::malformed("keyring", e))?;
    let db_key = parse_db_key(&wire.db_key)?;
    let identity = wire
        .identity
        .as_ref()
        .map(|b| LocalIdentity::from_secret_json(&b.0))
        .transpose()?;
    let state = wire.state.clone();
    let session = wire.session.clone();
    let mut profiles = BTreeMap::new();
    let mut active_did = None;

    if let Some(id) = &identity {
        let did = id.did.clone();
        let label = default_profile_label(session.as_ref(), true);
        let profile = AccountProfile::new(
            label,
            did.clone(),
            Some(id.clone()),
            state.clone(),
            session.clone(),
        );
        validate_profile(Some(&did), &profile)?;
        profiles.insert(did.clone(), profile);
        active_did = Some(did);
    } else if let Some(oauth_did) = session
        .as_ref()
        .and_then(|s| s.oauth.as_ref())
        .map(|o| o.did.clone())
    {
        let label = default_profile_label(session.as_ref(), true);
        let profile = AccountProfile::new(
            label,
            oauth_did.clone(),
            None,
            state.clone(),
            session.clone(),
        );
        validate_profile(Some(&oauth_did), &profile)?;
        profiles.insert(oauth_did.clone(), profile);
        active_did = Some(oauth_did);
    }

    let sync_state = SyncShadow::of(
        identity.as_ref(),
        &state,
        session.as_ref(),
        active_did.as_deref(),
    );
    Ok(KeyringContents {
        identity,
        state,
        db_key,
        session,
        profiles,
        active_did,
        session_policy: None,
        presence_public_key: None,
        website_icons: false,
        watchtower_breach_check: None,
        trusted_apps: Vec::new(),
        sync_state,
    })
}

fn decode_v3_contents(plain: &[u8]) -> Result<KeyringContents> {
    let wire: ContentsWireV3 =
        serde_json::from_slice(plain).map_err(|e| Error::malformed("keyring", e))?;
    let db_key = parse_db_key(&wire.db_key)?;
    let mut profiles = BTreeMap::new();
    for (did_key, pw) in &wire.profiles {
        let identity = pw
            .identity
            .as_ref()
            .map(|b| LocalIdentity::from_secret_json(&b.0))
            .transpose()?;
        let profile = AccountProfile::new(
            pw.label.clone(),
            pw.did.clone(),
            identity,
            pw.state.clone(),
            pw.session.clone(),
        );
        validate_profile(Some(did_key), &profile)?;
        profiles.insert(did_key.clone(), profile);
    }

    let (identity, state, session) = if let Some(active_did) = &wire.active_did {
        let active = profiles.get(active_did).ok_or_else(|| {
            Error::malformed(
                "keyring",
                format!("active_did {active_did} missing from profiles"),
            )
        })?;
        (
            active.identity.clone(),
            active.state.clone(),
            active.session.clone(),
        )
    } else {
        let identity = wire
            .unassigned_identity
            .as_ref()
            .map(|b| LocalIdentity::from_secret_json(&b.0))
            .transpose()?;
        let state = wire.unassigned_state.clone().unwrap_or(DeviceState::Fresh);
        let session = wire.unassigned_session.clone();
        (identity, state, session)
    };

    let sync_state = SyncShadow::of(
        identity.as_ref(),
        &state,
        session.as_ref(),
        wire.active_did.as_deref(),
    );
    Ok(KeyringContents {
        identity,
        state,
        db_key,
        session,
        profiles,
        active_did: wire.active_did.clone(),
        session_policy: wire.session_policy,
        presence_public_key: wire.presence_public_key.clone(),
        website_icons: wire.website_icons,
        watchtower_breach_check: wire.watchtower_breach_check,
        trusted_apps: wire.trusted_apps.clone(),
        sync_state,
    })
}

/// Decodes, authenticates, and deserializes raw keyring file bytes under `protector`.
pub fn open_keyring_bytes<P: KeyProtector + ?Sized>(
    raw: &[u8],
    protector: &P,
) -> Result<KeyringContents> {
    let file: FileWire = serde_json::from_slice(raw).map_err(|e| Error::malformed("keyring", e))?;
    if !matches!(
        file.version,
        V1_KEYRING_VERSION | V2_KEYRING_VERSION | KEYRING_FORMAT_VERSION
    ) {
        return Err(Error::malformed(
            "keyring",
            format!("unsupported keyring version {}", file.version),
        ));
    }
    if file.scheme != protector.scheme() {
        return Err(Error::Protocol(format!(
            "keyring is sealed with {}",
            file.scheme
        )));
    }
    let plain = protector.open_version(file.version, file.sealed.as_slice())?;
    match file.version {
        V1_KEYRING_VERSION | V2_KEYRING_VERSION => decode_v1_v2_contents(&plain),
        KEYRING_FORMAT_VERSION => decode_v3_contents(&plain),
        _ => unreachable!("version validated above"),
    }
}

fn save_unlocked<P: KeyProtector>(
    path: &Path,
    protector: &P,
    contents: &KeyringContents,
) -> Result<()> {
    let mut normalized = contents.clone();
    normalized.reconcile();
    for (did_key, profile) in &normalized.profiles {
        validate_profile(Some(did_key), profile)?;
    }
    if let Some(active) = &normalized.active_did
        && !normalized.profiles.contains_key(active)
    {
        return Err(Error::malformed(
            "keyring",
            format!("active_did {active} missing from profiles"),
        ));
    }

    let profiles = normalized
        .profiles
        .iter()
        .map(|(did, profile)| {
            (
                did.clone(),
                AccountProfileWire {
                    label: profile.label.clone(),
                    did: profile.did.clone(),
                    identity: profile
                        .identity
                        .as_ref()
                        .map(|i| SecretBytes(i.to_secret_json())),
                    state: profile.state.clone(),
                    session: profile.session.clone(),
                },
            )
        })
        .collect();

    let (unassigned_identity, unassigned_state, unassigned_session) =
        if normalized.active_did.is_none() {
            (
                normalized
                    .identity
                    .as_ref()
                    .map(|i| SecretBytes(i.to_secret_json())),
                Some(normalized.state.clone()),
                normalized.session.clone(),
            )
        } else {
            (None, None, None)
        };

    let wire = ContentsWireV3 {
        db_key: SecretBytes(Zeroizing::new(normalized.db_key.expose().to_vec())),
        profiles,
        active_did: normalized.active_did.clone(),
        unassigned_identity,
        unassigned_state,
        unassigned_session,
        session_policy: normalized.session_policy,
        presence_public_key: normalized.presence_public_key.clone(),
        website_icons: normalized.website_icons,
        watchtower_breach_check: normalized.watchtower_breach_check,
        trusted_apps: normalized.trusted_apps.clone(),
    };
    normalized.zeroize();
    drop(normalized);

    let mut plain = Zeroizing::new(Vec::with_capacity(4096));
    serde_json::to_writer(&mut *plain, &wire).expect("serializes");
    drop(wire);

    let file = FileWire {
        version: KEYRING_FORMAT_VERSION,
        scheme: protector.scheme().into(),
        sealed: Bytes(protector.seal(&plain)?),
    };
    drop(plain);

    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    reject_symlink(path)?;
    let mut builder = tempfile::Builder::new();
    builder.prefix(".keyring.").suffix(".tmp");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        builder.permissions(std::fs::Permissions::from_mode(0o600));
    }
    let mut tmp = builder
        .tempfile_in(dir)
        .map_err(|e| Error::port("keyring", e))?;
    let encoded = serde_json::to_vec_pretty(&file).expect("serializes");
    tmp.write_all(&encoded)
        .map_err(|e| Error::port("keyring", e))?;
    tmp.as_file()
        .sync_all()
        .map_err(|e| Error::port("keyring", e))?;
    tmp.persist(path)
        .map_err(|e| Error::port("keyring", e.error))?;
    #[cfg(unix)]
    {
        let dir_file = open_private_dir(dir)?;
        dir_file.sync_all().map_err(|e| Error::port("keyring", e))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use dern_core::keys::{AccountKeys, DeviceId, DeviceKeys, DeviceKind};

    #[test]
    fn a_device_key_keyring_opens_only_with_its_key_and_can_switch_back() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("keyring.json");
        assert_eq!(sealed_scheme(&path).unwrap(), None);
        let ring = Keyring::new(
            &path,
            AnyProtector::DeviceKey(DeviceKeyProtector::new([7; 32])),
        );
        let contents = ring.load().unwrap();
        ring.save(&contents).unwrap();
        assert_eq!(
            sealed_scheme(&path).unwrap().as_deref(),
            Some("device-key-xchacha20poly1305")
        );
        assert_eq!(
            ring.load().unwrap().db_key.expose(),
            contents.db_key.expose()
        );
        let wrong = Keyring::new(&path, DeviceKeyProtector::new([8; 32]));
        assert!(wrong.load().is_err());
        let passphrase = Keyring::new(&path, PassphraseProtector::new("pw").unwrap());
        assert!(passphrase.load().is_err(), "the scheme must match");
        // Re-sealing under a passphrase replaces the device key.
        passphrase.save(&contents).unwrap();
        assert!(ring.load().is_err());
        assert_eq!(
            passphrase.load().unwrap().db_key.expose(),
            contents.db_key.expose()
        );
    }

    #[test]
    fn password_sessions_from_before_oauth_still_load() {
        let old = r#"{"pds":"http://p","identifier":"a.test","password":"pw","plc":"http://plc"}"#;
        let s: SessionConfig = serde_json::from_str(old).unwrap();
        assert_eq!(s.password, "pw");
        assert!(s.oauth.is_none());
        assert!(!serde_json::to_string(&s).unwrap().contains("oauth"));
    }

    #[test]
    fn session_debug_hides_secrets() {
        let s = SessionConfig {
            pds: "http://p".into(),
            identifier: "a.test".into(),
            password: "hunter2".into(),
            plc: "http://plc".into(),
            oauth: Some(OAuthSession {
                did: "did:a".into(),
                pds: "http://p".into(),
                issuer: "http://p".into(),
                token_endpoint: "http://p/oauth/token".into(),
                client_id: "http://localhost".into(),
                dpop_key: "secret-key".into(),
                refresh_token: "secret-refresh".into(),
                revocation_endpoint: Some("http://p/oauth/revoke".into()),
                access_token: Some("secret-access".into()),
                expires_at: Some(1_700_000_000),
            }),
        };
        let shown = format!("{s:?} {:?}", s.oauth);
        for secret in ["hunter2", "secret-key", "secret-refresh", "secret-access"] {
            assert!(!shown.contains(secret), "{shown}");
        }
    }

    #[test]
    fn keyring_round_trips_and_rejects_wrong_passphrase() {
        let dir = tempfile::tempdir().unwrap();
        let state_dir = dir.path().join("state");
        let path = state_dir.join("keyring.json");
        let ring = Keyring::new(&path, PassphraseProtector::new("correct horse").unwrap());
        let mut contents = ring.load().unwrap();
        contents.identity = Some(LocalIdentity {
            did: "did:a".into(),
            device: DeviceKeys::generate(),
            kind: DeviceKind::Full,
            name: "laptop".into(),
            account: Some(AccountKeys::generate()),
        });
        ring.save(&contents).unwrap();

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            assert_eq!(
                std::fs::metadata(&state_dir).unwrap().permissions().mode() & 0o777,
                0o700
            );
            assert_eq!(
                std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }

        let loaded = ring.load().unwrap();
        assert_eq!(
            loaded.identity.unwrap().device.public(),
            contents.identity.unwrap().device.public()
        );
        assert_eq!(loaded.db_key, contents.db_key);
        assert!(
            Keyring::new(&path, PassphraseProtector::new("wrong").unwrap())
                .load()
                .is_err()
        );
    }

    #[test]
    fn empty_passphrase_is_rejected() {
        assert!(PassphraseProtector::new("").is_err());
        let p = PassphraseProtector {
            passphrase: Zeroizing::new(String::new()),
        };
        assert!(p.seal(b"secret").is_err());
        let dir = tempfile::tempdir().unwrap();
        let ring = Keyring::new(dir.path().join("keyring.json"), p);
        assert!(ring.save(&KeyringContents::fresh()).is_err());
    }

    #[test]
    fn version_and_aad_prevent_downgrade_or_parameter_tampering() {
        #[derive(Serialize)]
        struct LegacyWrite {
            salt: Bytes,
            nonce: Bytes,
            ct: Bytes,
        }

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("keyring.json");
        let protector = PassphraseProtector::new("correct horse").unwrap();
        let ring = Keyring::new(&path, PassphraseProtector::new("correct horse").unwrap());
        let contents = ring.load().unwrap();
        ring.save(&contents).unwrap();

        let raw = std::fs::read(&path).unwrap();
        let mut file: FileWire = serde_json::from_slice(&raw).unwrap();
        assert_eq!(file.version, KEYRING_FORMAT_VERSION);

        // Downgrading FileWire.version to 1 or 2 must fail AEAD authentication.
        let mut downgraded = FileWire {
            version: V1_KEYRING_VERSION,
            scheme: file.scheme.clone(),
            sealed: file.sealed.clone(),
        };
        std::fs::write(&path, serde_json::to_vec(&downgraded).unwrap()).unwrap();
        assert!(ring.load().is_err());

        downgraded.version = V2_KEYRING_VERSION;
        std::fs::write(&path, serde_json::to_vec(&downgraded).unwrap()).unwrap();
        assert!(ring.load().is_err());

        // Unsupported version must fail.
        downgraded.version = 99;
        std::fs::write(&path, serde_json::to_vec(&downgraded).unwrap()).unwrap();
        assert!(ring.load().is_err());
        assert!(sealed_scheme(&path).is_err());

        // Tampering Argon2id m_cost inside Envelope must fail AEAD authentication.
        let mut env: Envelope = serde_json::from_slice(file.sealed.as_slice()).unwrap();
        assert_eq!(env.m_cost, DEFAULT_M_COST);
        assert_eq!(env.t_cost, DEFAULT_T_COST);
        assert_eq!(env.p_cost, DEFAULT_P_COST);
        env.m_cost = MIN_M_COST;
        file.sealed = Bytes(serde_json::to_vec(&env).unwrap());
        std::fs::write(&path, serde_json::to_vec(&file).unwrap()).unwrap();
        assert!(ring.load().is_err());

        // Legacy v1 files remain readable and migrate to v3 on save.
        let salt: [u8; 16] = random();
        let legacy_key = protector
            .derive(&salt, DEFAULT_M_COST, DEFAULT_T_COST, DEFAULT_P_COST)
            .unwrap();
        let wire = ContentsWireV2 {
            identity: None,
            state: DeviceState::Fresh,
            db_key: SecretBytes(Zeroizing::new(contents.db_key.expose().to_vec())),
            session: None,
        };
        let plain = serde_json::to_vec(&wire).unwrap();
        let (nonce, ct) = legacy_key.seal(LEGACY_AAD, &plain);
        let legacy_sealed = serde_json::to_vec(&LegacyWrite {
            salt: Bytes::from(salt),
            nonce,
            ct,
        })
        .unwrap();
        let legacy_file = FileWire {
            version: V1_KEYRING_VERSION,
            scheme: protector.scheme().into(),
            sealed: Bytes(legacy_sealed),
        };
        std::fs::write(&path, serde_json::to_vec(&legacy_file).unwrap()).unwrap();
        let loaded = ring.load().unwrap();
        assert_eq!(loaded.db_key, contents.db_key);
        ring.save(&loaded).unwrap();
        let migrated: FileWire = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(migrated.version, KEYRING_FORMAT_VERSION);
    }

    #[test]
    fn v2_single_account_keyring_migrates_seamlessly_to_v3() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("v2.json");
        let protector = DeviceKeyProtector::new([0x33; 32]);
        let db_key = SymmetricKey::generate();
        let id = LocalIdentity {
            did: "did:plc:personal1234567890abcdef".into(),
            device: DeviceKeys::generate(),
            kind: DeviceKind::Full,
            name: "laptop".into(),
            account: Some(AccountKeys::generate()),
        };
        let state = DeviceState::Active {
            did: id.did.clone(),
            device: id.device.id(),
        };
        let session = SessionConfig {
            pds: "https://pds.personal.example".into(),
            identifier: "alice.example".into(),
            password: String::new(),
            plc: "https://plc.directory".into(),
            oauth: Some(OAuthSession {
                did: id.did.clone(),
                pds: "https://pds.personal.example".into(),
                issuer: "https://pds.personal.example".into(),
                token_endpoint: "https://pds.personal.example/oauth/token".into(),
                client_id: "http://localhost".into(),
                dpop_key: "dpop-v2".into(),
                refresh_token: "rt-v2".into(),
                revocation_endpoint: None,
                access_token: Some("at-v2".into()),
                expires_at: Some(200),
            }),
        };
        let v2_wire = ContentsWireV2 {
            identity: Some(SecretBytes(id.to_secret_json())),
            state: state.clone(),
            db_key: SecretBytes(Zeroizing::new(db_key.expose().to_vec())),
            session: Some(session),
        };
        let v2_plain = Zeroizing::new(serde_json::to_vec(&v2_wire).unwrap());
        let v2_aad = device_key_aad(V2_KEYRING_VERSION, protector.scheme());
        let (nonce, ct) = protector.key.seal(v2_aad.as_bytes(), &v2_plain);
        let v2_sealed = serde_json::to_vec(&KeyEnvelope { nonce, ct }).unwrap();
        let v2_file = FileWire {
            version: V2_KEYRING_VERSION,
            scheme: protector.scheme().into(),
            sealed: Bytes(v2_sealed),
        };
        std::fs::write(&path, serde_json::to_vec(&v2_file).unwrap()).unwrap();

        let ring = Keyring::new(&path, protector);
        let loaded = ring.load().unwrap();
        assert_eq!(loaded.db_key, db_key);
        assert_eq!(loaded.active_did.as_deref(), Some(id.did.as_str()));
        assert_eq!(loaded.profiles().len(), 1);
        assert_eq!(
            loaded.active_profile().unwrap().label,
            "alice.example".to_owned()
        );
        assert_eq!(
            loaded.identity.as_ref().unwrap().device.public(),
            id.device.public()
        );
        assert_eq!(loaded.state, state);

        ring.save(&loaded).unwrap();
        let saved: FileWire = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved.version, KEYRING_FORMAT_VERSION);
        let reloaded = ring.load().unwrap();
        assert_eq!(reloaded.active_did.as_deref(), Some(id.did.as_str()));
        assert_eq!(reloaded.profiles().len(), 1);
    }

    fn make_test_profile(label: &str, did: &str, dev_name: &str, rt: &str) -> AccountProfile {
        let id = LocalIdentity {
            did: did.into(),
            device: DeviceKeys::generate(),
            kind: DeviceKind::Full,
            name: dev_name.into(),
            account: None,
        };
        let state = DeviceState::Active {
            did: did.into(),
            device: id.device.id(),
        };
        let session = SessionConfig {
            pds: "https://pds.example".into(),
            identifier: format!("{label}.example"),
            password: String::new(),
            plc: "https://plc.directory".into(),
            oauth: Some(OAuthSession {
                did: did.into(),
                pds: "https://pds.example".into(),
                issuer: "https://pds.example".into(),
                token_endpoint: "https://pds.example/oauth/token".into(),
                client_id: "http://localhost".into(),
                dpop_key: format!("dpop-{label}"),
                refresh_token: rt.into(),
                revocation_endpoint: None,
                access_token: Some(format!("at-{label}")),
                expires_at: Some(999),
            }),
        };
        AccountProfile::new(label, did, Some(id), state, Some(session))
    }

    fn profile_rt(profile: &AccountProfile) -> &str {
        profile
            .session
            .as_ref()
            .unwrap()
            .oauth
            .as_ref()
            .unwrap()
            .refresh_token
            .as_str()
    }

    #[test]
    fn multi_account_profiles_round_trip_switch_remove_and_preserve_compat() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("multi.json");
        let ring = Keyring::new(&path, DeviceKeyProtector::new([0x44; 32]));

        let personal = make_test_profile("Personal", "did:plc:personal", "laptop", "rt-personal");
        let work = make_test_profile("Work", "did:plc:work", "work-mac", "rt-work");
        let family = make_test_profile("Family", "did:plc:family", "phone", "rt-family");

        let mut contents = ring.load().unwrap();
        contents.add_profile(personal.clone()).unwrap();
        contents.add_profile(work.clone()).unwrap();
        contents.add_profile(family.clone()).unwrap();

        assert_eq!(contents.profiles().len(), 3);
        assert_eq!(contents.active_did.as_deref(), Some("did:plc:personal"));
        assert_eq!(contents.identity.as_ref().unwrap().did, "did:plc:personal");
        assert_eq!(contents.active_profile().unwrap().label, "Personal");

        contents.switch_profile("did:plc:work").unwrap();
        assert_eq!(contents.active_did.as_deref(), Some("did:plc:work"));
        assert_eq!(contents.identity.as_ref().unwrap().did, "did:plc:work");
        assert_eq!(profile_rt(contents.active_profile().unwrap()), "rt-work");

        contents.active_profile_mut().unwrap().label = "Acme Work".into();
        ring.save(&contents).unwrap();

        // Legacy grant_sink modifying `c.session` directly syncs into the active profile.
        ring.try_update(|c| {
            let oauth = c.session.as_mut().unwrap().oauth.as_mut().unwrap();
            assert_eq!(oauth.did, "did:plc:work");
            oauth.refresh_token = "rt-work-rotated".into();
            Ok(Some(()))
        })
        .unwrap();

        let loaded = ring.load().unwrap();
        assert_eq!(loaded.profiles().len(), 3);
        assert_eq!(loaded.active_did.as_deref(), Some("did:plc:work"));
        assert_eq!(loaded.active_profile().unwrap().label, "Acme Work");
        assert_eq!(
            profile_rt(loaded.active_profile().unwrap()),
            "rt-work-rotated"
        );
        assert_eq!(
            profile_rt(loaded.profile("did:plc:personal").unwrap()),
            "rt-personal"
        );
        assert_eq!(
            profile_rt(loaded.profile("did:plc:family").unwrap()),
            "rt-family"
        );

        let mut updated = loaded;
        assert_eq!(
            updated.remove_profile("did:plc:work").unwrap().did,
            "did:plc:work"
        );
        assert_eq!(updated.profiles().len(), 2);
        assert_eq!(updated.active_did.as_deref(), Some("did:plc:family"));
        assert_eq!(updated.identity.as_ref().unwrap().did, "did:plc:family");

        updated.remove_profile("did:plc:family").unwrap();
        updated.remove_profile("did:plc:personal").unwrap();
        assert!(updated.profiles().is_empty());
        assert_eq!(updated.active_did, None);
        assert!(updated.identity.is_none());
        assert_eq!(updated.state, DeviceState::Fresh);
        assert!(updated.session.is_none());
        assert!(updated.switch_profile("did:plc:missing").is_err());

        let dbg = format!("{updated:?} {personal:?}");
        assert!(!dbg.contains("rt-personal"));
        assert!(!dbg.contains("dpop-Personal"));
    }

    #[test]
    fn account_profile_and_contents_zeroize_secrets() {
        let id = LocalIdentity {
            did: "did:plc:zero".into(),
            device: DeviceKeys::generate(),
            kind: DeviceKind::Full,
            name: "phone".into(),
            account: Some(AccountKeys::generate()),
        };
        let mut profile = AccountProfile::new(
            "Work",
            "did:plc:zero",
            Some(id),
            DeviceState::Active {
                did: "did:plc:zero".into(),
                device: DeviceId("dev1".into()),
            },
            Some(SessionConfig {
                pds: "https://pds.example".into(),
                identifier: "z.example".into(),
                password: "super-secret-password".into(),
                plc: "https://plc.directory".into(),
                oauth: None,
            }),
        );
        profile.zeroize();
        assert_eq!(profile.label, "");
        assert_eq!(profile.did, "");
        assert!(profile.identity.is_none());
        assert_eq!(profile.state, DeviceState::Fresh);
        assert!(profile.session.is_none());

        let mut contents = KeyringContents::fresh();
        contents
            .add_profile(AccountProfile::new(
                "Personal",
                "did:plc:p",
                None,
                DeviceState::Fresh,
                None,
            ))
            .unwrap();
        contents.zeroize();
        assert!(contents.profiles().is_empty());
        assert_eq!(contents.active_did, None);
        assert_eq!(contents.db_key.expose(), &[0u8; 32]);
    }

    #[test]
    fn concurrent_updates_and_rekey_preserve_all_updates() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("keyring.json");
        let ring = Keyring::new(&path, DeviceKeyProtector::new([9; 32]));
        let mut init = ring.load().unwrap();
        init.session = Some(SessionConfig {
            pds: "https://pds.example".into(),
            identifier: "alice.example".into(),
            password: String::new(),
            plc: "https://plc.directory".into(),
            oauth: Some(OAuthSession {
                did: "did:plc:alice".into(),
                pds: "https://pds.example".into(),
                issuer: "https://pds.example".into(),
                token_endpoint: "https://pds.example/oauth/token".into(),
                client_id: "http://localhost".into(),
                dpop_key: "dpop".into(),
                refresh_token: "rt-0".into(),
                revocation_endpoint: None,
                access_token: Some("at-0".into()),
                expires_at: Some(100),
            }),
        });
        ring.save(&init).unwrap();

        let threads = 8usize;
        let iters = 10usize;
        std::thread::scope(|s| {
            for _ in 0..threads {
                let p = path.clone();
                s.spawn(move || {
                    let r = Keyring::new(&p, DeviceKeyProtector::new([9; 32]));
                    for _ in 0..iters {
                        r.update(|c| {
                            let oauth = c.session.as_mut().unwrap().oauth.as_mut().unwrap();
                            let n: usize = oauth
                                .refresh_token
                                .strip_prefix("rt-")
                                .unwrap()
                                .parse()
                                .unwrap();
                            oauth.refresh_token = format!("rt-{}", n + 1);
                            Ok(())
                        })
                        .unwrap();
                    }
                });
            }
        });

        let final_contents = ring.load().unwrap();
        let final_rt = final_contents
            .session
            .as_ref()
            .unwrap()
            .oauth
            .as_ref()
            .unwrap()
            .refresh_token
            .as_str();
        assert_eq!(final_rt, format!("rt-{}", threads * iters));

        // Verify rekey updates protector atomically.
        let new_protector = DeviceKeyProtector::new([10; 32]);
        ring.rekey(&new_protector, |c| {
            c.session
                .as_mut()
                .unwrap()
                .oauth
                .as_mut()
                .unwrap()
                .refresh_token = "rt-rekeyed".into();
            Ok(())
        })
        .unwrap();
        assert!(ring.load().is_err());
        let ring2 = Keyring::new(&path, new_protector);
        let loaded2 = ring2.load().unwrap();
        assert_eq!(
            loaded2
                .session
                .as_ref()
                .unwrap()
                .oauth
                .as_ref()
                .unwrap()
                .refresh_token,
            "rt-rekeyed"
        );
    }

    #[test]
    fn the_website_icon_opt_in_is_sealed_and_off_by_default() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("keyring.json");
        let ring = Keyring::new(&path, PassphraseProtector::new("correct horse").unwrap());
        // A keyring written before the opt-in existed opens with it off.
        let contents = ring.load().unwrap();
        assert!(!contents.website_icons);
        ring.save(&contents).unwrap();
        assert!(!ring.load().unwrap().website_icons);
        assert!(
            !std::fs::read_to_string(&path)
                .unwrap()
                .contains("website_icons")
        );

        ring.update(|contents| {
            contents.website_icons = true;
            Ok(())
        })
        .unwrap();
        assert!(ring.load().unwrap().website_icons);
        // Sealed: the plain file does not show it.
        assert!(
            !std::fs::read_to_string(&path)
                .unwrap()
                .contains("website_icons")
        );
        ring.update(|contents| {
            contents.website_icons = false;
            Ok(())
        })
        .unwrap();
        assert!(!ring.load().unwrap().website_icons);
    }

    #[test]
    fn the_watchtower_breach_check_choice_is_sealed_and_unset_by_default() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("keyring.json");
        let ring = Keyring::new(&path, PassphraseProtector::new("correct horse").unwrap());
        // A keyring written before the choice existed opens without one.
        let contents = ring.load().unwrap();
        assert_eq!(contents.watchtower_breach_check, None);
        ring.save(&contents).unwrap();
        assert_eq!(ring.load().unwrap().watchtower_breach_check, None);

        for choice in [Some(true), Some(false), None] {
            ring.update(|contents| {
                contents.watchtower_breach_check = choice;
                Ok(())
            })
            .unwrap();
            assert_eq!(ring.load().unwrap().watchtower_breach_check, choice);
            // Sealed: the plain file does not show it.
            assert!(
                !std::fs::read_to_string(&path)
                    .unwrap()
                    .contains("watchtower_breach_check")
            );
        }
    }

    #[test]
    fn trusted_apps_are_sealed_empty_by_default_and_survive_a_rekey() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("keyring.json");
        let ring = Keyring::new(&path, PassphraseProtector::new("correct horse").unwrap());
        let contents = ring.load().unwrap();
        ring.save(&contents).unwrap();
        assert_eq!(ring.load().unwrap().trusted_apps, []);

        let app = StoredTrustedApp {
            package: "com.example.browser".into(),
            cert_sha256: "ab".repeat(32),
        };
        ring.update(|contents| {
            contents.trusted_apps.push(app.clone());
            Ok(())
        })
        .unwrap();
        // Sealed: the plain file does not show it.
        let raw = std::fs::read_to_string(&path).unwrap();
        assert!(!raw.contains("trusted_apps") && !raw.contains("com.example.browser"));
        let rekeyed = PassphraseProtector::new("battery staple").unwrap();
        ring.rekey(&rekeyed, |_| Ok(())).unwrap();
        let reopened = Keyring::new(&path, rekeyed).load().unwrap();
        assert_eq!(reopened.trusted_apps, [app]);
    }

    #[test]
    fn the_session_policy_is_sealed_and_optional() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("keyring.json");
        let ring = Keyring::new(&path, PassphraseProtector::new("correct horse").unwrap());
        // A keyring written before the policy existed opens without one.
        let contents = ring.load().unwrap();
        ring.save(&contents).unwrap();
        assert_eq!(ring.load().unwrap().session_policy, None);
        let raw = std::fs::read_to_string(&path).unwrap();
        assert!(!raw.contains("session_policy"));

        let policy = StoredSessionPolicy {
            idle_ttl_secs: 60,
            background_grace_secs: 0,
        };
        ring.update(|contents| {
            contents.session_policy = Some(policy);
            Ok(())
        })
        .unwrap();
        assert_eq!(ring.load().unwrap().session_policy, Some(policy));
        // Sealed: the plain file does not show it.
        let raw = std::fs::read_to_string(&path).unwrap();
        assert!(!raw.contains("idle_ttl_secs"));
        // Re-keying keeps it.
        let rekeyed = PassphraseProtector::new("battery staple").unwrap();
        ring.rekey(&rekeyed, |_| Ok(())).unwrap();
        let reopened = Keyring::new(&path, rekeyed).load().unwrap();
        assert_eq!(reopened.session_policy, Some(policy));
    }

    #[test]
    fn the_presence_key_is_sealed_optional_and_survives_a_rekey() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("keyring.json");
        let ring = Keyring::new(&path, PassphraseProtector::new("correct horse").unwrap());
        // A keyring sealed before presence enrolment opens without a key.
        let contents = ring.load().unwrap();
        ring.save(&contents).unwrap();
        assert_eq!(ring.load().unwrap().presence_public_key, None);
        let raw = std::fs::read_to_string(&path).unwrap();
        assert!(!raw.contains("presence_public_key"));

        let key = vec![4u8; 65];
        ring.update(|contents| {
            contents.presence_public_key = Some(key.clone());
            Ok(())
        })
        .unwrap();
        assert_eq!(ring.load().unwrap().presence_public_key, Some(key.clone()));
        let raw = std::fs::read_to_string(&path).unwrap();
        assert!(!raw.contains("presence_public_key"));
        let rekeyed = PassphraseProtector::new("battery staple").unwrap();
        ring.rekey(&rekeyed, |_| Ok(())).unwrap();
        let reopened = Keyring::new(&path, rekeyed).load().unwrap();
        assert_eq!(reopened.presence_public_key, Some(key));
    }

    #[cfg(unix)]
    #[test]
    fn refuses_symlinks_for_keyring_lock_and_state_dir() {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("outside-target");
        std::fs::write(&target, b"victim").unwrap();

        let sym_keyring = dir.path().join("symlinked-keyring.json");
        symlink(&target, &sym_keyring).unwrap();
        assert!(sealed_scheme(&sym_keyring).is_err());
        let ring = Keyring::new(
            &sym_keyring,
            AnyProtector::DeviceKey(DeviceKeyProtector::new([9; 32])),
        );
        assert!(ring.load().is_err());
        assert!(ring.save(&KeyringContents::fresh()).is_err());

        let sym_lock_base = dir.path().join("with-symlinked-lock.json");
        symlink(&target, lock_path(&sym_lock_base)).unwrap();
        let ring_lock = Keyring::new(
            &sym_lock_base,
            AnyProtector::DeviceKey(DeviceKeyProtector::new([9; 32])),
        );
        assert!(ring_lock.load().is_err());

        let real_dir = dir.path().join("real-state");
        std::fs::create_dir(&real_dir).unwrap();
        let sym_dir = dir.path().join("sym-state");
        symlink(&real_dir, &sym_dir).unwrap();
        let ring_dir = Keyring::new(
            sym_dir.join("keyring.json"),
            AnyProtector::DeviceKey(DeviceKeyProtector::new([9; 32])),
        );
        assert!(ring_dir.save(&KeyringContents::fresh()).is_err());
    }
}
