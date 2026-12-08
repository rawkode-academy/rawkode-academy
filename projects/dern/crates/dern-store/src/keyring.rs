//! The keyring file: everything secret this device holds, sealed at rest.

use std::io::Write as _;
use std::path::{Path, PathBuf};

use argon2::{Algorithm, Argon2, Params, Version};
use dern_core::crypto::{SymmetricKey, random};
use dern_core::device::DeviceState;
use dern_core::encoding::{Bytes, Transcript};
use dern_core::keys::LocalIdentity;
use dern_core::{Error, Result};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

const LEGACY_KEYRING_VERSION: u32 = 1;
const KEYRING_FORMAT_VERSION: u32 = 2;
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
            LEGACY_KEYRING_VERSION | KEYRING_FORMAT_VERSION => self.open(sealed),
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
            LEGACY_KEYRING_VERSION => {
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
            KEYRING_FORMAT_VERSION => {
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
            LEGACY_KEYRING_VERSION => LEGACY_AAD.to_vec(),
            KEYRING_FORMAT_VERSION => device_key_aad(version, self.scheme()).as_bytes().to_vec(),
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

fn ensure_private_dir(dir: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt as _, PermissionsExt as _};
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true).mode(0o700);
        builder.create(dir).map_err(|e| Error::port("keyring", e))?;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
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
    }
    let file = opts.open(&lock).map_err(|e| Error::port("keyring", e))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&lock, std::fs::Permissions::from_mode(0o600))
            .map_err(|e| Error::port("keyring", e))?;
    }
    Ok(fd_lock::RwLock::new(file))
}

/// The scheme a keyring file is sealed with, or `None` if there is no file,
/// so a client can ask for the right secret.
pub fn sealed_scheme(path: &Path) -> Result<Option<String>> {
    if !path.exists() {
        return Ok(None);
    }
    let lock = open_lock_file(path)?;
    let _guard = lock.read().map_err(|e| Error::port("keyring", e))?;
    match std::fs::read(path) {
        Ok(raw) => {
            let file: FileWire =
                serde_json::from_slice(&raw).map_err(|e| Error::malformed("keyring", e))?;
            if !matches!(
                file.version,
                LEGACY_KEYRING_VERSION | KEYRING_FORMAT_VERSION
            ) {
                return Err(Error::malformed(
                    "keyring",
                    format!("unsupported keyring version {}", file.version),
                ));
            }
            Ok(Some(file.scheme))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(Error::port("keyring", e)),
    }
}

/// What the keyring holds.
#[derive(Clone)]
pub struct KeyringContents {
    /// This device's identity; absent until initialised or paired.
    pub identity: Option<LocalIdentity>,
    /// Lifecycle state.
    pub state: DeviceState,
    /// Key of the local Turso database.
    pub db_key: SymmetricKey,
    /// How to sign in to the PDS.
    pub session: Option<SessionConfig>,
}

impl KeyringContents {
    fn fresh() -> Self {
        Self {
            identity: None,
            state: DeviceState::Fresh,
            db_key: SymmetricKey::generate(),
            session: None,
        }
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
struct ContentsWire {
    identity: Option<SecretBytes>,
    state: DeviceState,
    db_key: SecretBytes,
    session: Option<SessionConfig>,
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
        let raw = match std::fs::read(&self.path) {
            Ok(raw) => raw,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok(KeyringContents::fresh());
            }
            Err(e) => return Err(Error::port("keyring", e)),
        };
        open_keyring_bytes(&raw, &self.protector)
    }
}

/// Decodes, authenticates, and deserializes raw keyring file bytes under `protector`.
pub fn open_keyring_bytes<P: KeyProtector + ?Sized>(
    raw: &[u8],
    protector: &P,
) -> Result<KeyringContents> {
    let file: FileWire = serde_json::from_slice(raw).map_err(|e| Error::malformed("keyring", e))?;
    if !matches!(
        file.version,
        LEGACY_KEYRING_VERSION | KEYRING_FORMAT_VERSION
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
    let wire: ContentsWire =
        serde_json::from_slice(&plain).map_err(|e| Error::malformed("keyring", e))?;
    let mut db_key_arr = Zeroizing::new([0u8; 32]);
    let db_slice = wire.db_key.0.as_slice();
    if db_slice.len() != 32 {
        return Err(Error::malformed(
            "db key",
            format!("expected 32 bytes, got {}", db_slice.len()),
        ));
    }
    db_key_arr.copy_from_slice(db_slice);
    let identity = wire
        .identity
        .as_ref()
        .map(|b| LocalIdentity::from_secret_json(&b.0))
        .transpose()?;
    Ok(KeyringContents {
        identity,
        state: wire.state,
        db_key: SymmetricKey::from_bytes(*db_key_arr),
        session: wire.session,
    })
}

fn save_unlocked<P: KeyProtector>(
    path: &Path,
    protector: &P,
    contents: &KeyringContents,
) -> Result<()> {
    let wire = ContentsWire {
        identity: contents
            .identity
            .as_ref()
            .map(|i| SecretBytes(i.to_secret_json())),
        state: contents.state.clone(),
        db_key: SecretBytes(Zeroizing::new(contents.db_key.expose().to_vec())),
        session: contents.session.clone(),
    };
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
        let dir_file = std::fs::File::open(dir).map_err(|e| Error::port("keyring", e))?;
        dir_file.sync_all().map_err(|e| Error::port("keyring", e))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use dern_core::keys::{AccountKeys, DeviceKeys, DeviceKind};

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

        // Downgrading FileWire.version to 1 must fail AEAD authentication.
        let mut downgraded = FileWire {
            version: LEGACY_KEYRING_VERSION,
            scheme: file.scheme.clone(),
            sealed: file.sealed.clone(),
        };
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

        // Legacy v1 files remain readable and migrate to v2 on save.
        let salt: [u8; 16] = random();
        let legacy_key = protector
            .derive(&salt, DEFAULT_M_COST, DEFAULT_T_COST, DEFAULT_P_COST)
            .unwrap();
        let wire = ContentsWire {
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
            version: LEGACY_KEYRING_VERSION,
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
}
