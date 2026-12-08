//! The keyring file: everything secret this device holds, sealed at rest.

use std::path::{Path, PathBuf};

use argon2::{Algorithm, Argon2, Params, Version};
use dern_core::crypto::{SymmetricKey, random};
use dern_core::device::DeviceState;
use dern_core::encoding::Bytes;
use dern_core::keys::LocalIdentity;
use dern_core::{Error, Result};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

/// Seals and opens the keyring's contents.
///
/// The passphrase implementation is the default; an OS keychain, Secure
/// Enclave or passkey-PRF implementation can be swapped in.
pub trait KeyProtector: Send + Sync {
    /// Short identifier written into the file, e.g. `argon2id`.
    fn scheme(&self) -> &'static str;
    /// Encrypts `plaintext`, returning opaque bytes.
    fn seal(&self, plaintext: &[u8]) -> Result<Vec<u8>>;
    /// Decrypts bytes produced by [`KeyProtector::seal`].
    fn open(&self, sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>>;
}

/// Argon2id passphrase protection with XChaCha20-Poly1305.
pub struct PassphraseProtector {
    passphrase: Zeroizing<String>,
}

impl PassphraseProtector {
    /// Uses the given passphrase.
    #[must_use]
    pub fn new(passphrase: impl Into<String>) -> Self {
        Self {
            passphrase: Zeroizing::new(passphrase.into()),
        }
    }

    fn derive(&self, salt: &[u8]) -> Result<SymmetricKey> {
        // 64 MiB, 3 passes: the OWASP-recommended Argon2id baseline.
        let params =
            Params::new(64 * 1024, 3, 1, Some(32)).map_err(|e| Error::port("argon2", e))?;
        let mut out = [0u8; 32];
        Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
            .hash_password_into(self.passphrase.as_bytes(), salt, &mut out)
            .map_err(|e| Error::port("argon2", e))?;
        Ok(SymmetricKey::from_bytes(out))
    }
}

#[derive(Serialize, Deserialize)]
struct Envelope {
    salt: Bytes,
    nonce: Bytes,
    ct: Bytes,
}

impl KeyProtector for PassphraseProtector {
    fn scheme(&self) -> &'static str {
        "argon2id-xchacha20poly1305"
    }

    fn seal(&self, plaintext: &[u8]) -> Result<Vec<u8>> {
        let salt: [u8; 16] = random();
        let (nonce, ct) = self.derive(&salt)?.seal(b"dern/v1/keyring", plaintext);
        Ok(serde_json::to_vec(&Envelope {
            salt: Bytes::from(salt),
            nonce,
            ct,
        })
        .expect("serializes"))
    }

    fn open(&self, sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
        let env: Envelope =
            serde_json::from_slice(sealed).map_err(|e| Error::malformed("keyring", e))?;
        let key = self.derive(env.salt.as_slice())?;
        key.open(
            "keyring (wrong passphrase?)",
            &env.nonce,
            b"dern/v1/keyring",
            env.ct.as_slice(),
        )
        .map(Zeroizing::new)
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
        let (nonce, ct) = self.key.seal(b"dern/v1/keyring", plaintext);
        Ok(serde_json::to_vec(&KeyEnvelope { nonce, ct }).expect("serializes"))
    }

    fn open(&self, sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
        let env: KeyEnvelope =
            serde_json::from_slice(sealed).map_err(|e| Error::malformed("keyring", e))?;
        self.key
            .open(
                "keyring (wrong device key?)",
                &env.nonce,
                b"dern/v1/keyring",
                env.ct.as_slice(),
            )
            .map(Zeroizing::new)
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
}

/// The scheme a keyring file is sealed with, or `None` if there is no file,
/// so a client can ask for the right secret.
pub fn sealed_scheme(path: &Path) -> Result<Option<String>> {
    match std::fs::read(path) {
        Ok(raw) => {
            let file: FileWire =
                serde_json::from_slice(&raw).map_err(|e| Error::malformed("keyring", e))?;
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

/// How this device signs in to its PDS.
#[derive(Clone, Serialize, Deserialize)]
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
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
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
}

impl std::fmt::Debug for OAuthSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OAuthSession")
            .field("did", &self.did)
            .field("issuer", &self.issuer)
            .finish_non_exhaustive()
    }
}

#[derive(Serialize, Deserialize)]
struct ContentsWire {
    identity: Option<Bytes>,
    state: DeviceState,
    db_key: Bytes,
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

    /// Loads the keyring, or returns fresh contents if the file is absent.
    pub fn load(&self) -> Result<KeyringContents> {
        let raw = match std::fs::read(&self.path) {
            Ok(raw) => raw,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok(KeyringContents {
                    identity: None,
                    state: DeviceState::Fresh,
                    db_key: SymmetricKey::generate(),
                    session: None,
                });
            }
            Err(e) => return Err(Error::port("keyring", e)),
        };
        let file: FileWire =
            serde_json::from_slice(&raw).map_err(|e| Error::malformed("keyring", e))?;
        if file.scheme != self.protector.scheme() {
            return Err(Error::Protocol(format!(
                "keyring is sealed with {}",
                file.scheme
            )));
        }
        let plain = self.protector.open(file.sealed.as_slice())?;
        let wire: ContentsWire =
            serde_json::from_slice(&plain).map_err(|e| Error::malformed("keyring", e))?;
        Ok(KeyringContents {
            identity: wire
                .identity
                .map(|b| LocalIdentity::from_secret_json(b.as_slice()))
                .transpose()?,
            state: wire.state,
            db_key: SymmetricKey::from_bytes(wire.db_key.to_array("db key")?),
            session: wire.session,
        })
    }

    /// Seals and writes the keyring atomically, readable only by the owner.
    pub fn save(&self, contents: &KeyringContents) -> Result<()> {
        let wire = ContentsWire {
            identity: contents
                .identity
                .as_ref()
                .map(|i| Bytes(i.to_secret_json().to_vec())),
            state: contents.state.clone(),
            db_key: Bytes::from(*contents.db_key.expose()),
            session: contents.session.clone(),
        };
        let plain = Zeroizing::new(serde_json::to_vec(&wire).expect("serializes"));
        let file = FileWire {
            version: 1,
            scheme: self.protector.scheme().into(),
            sealed: Bytes(self.protector.seal(&plain)?),
        };
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| Error::port("keyring", e))?;
        }
        let tmp = self.path.with_extension("tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(&file).expect("serializes"))
            .map_err(|e| Error::port("keyring", e))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))
                .map_err(|e| Error::port("keyring", e))?;
        }
        std::fs::rename(&tmp, &self.path).map_err(|e| Error::port("keyring", e))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let passphrase = Keyring::new(&path, PassphraseProtector::new("pw"));
        assert!(passphrase.load().is_err(), "the scheme must match");
        // Re-sealing under a passphrase replaces the device key.
        passphrase.save(&contents).unwrap();
        assert!(ring.load().is_err());
        assert_eq!(
            passphrase.load().unwrap().db_key.expose(),
            contents.db_key.expose()
        );
    }
    use dern_core::keys::{AccountKeys, DeviceKeys, DeviceKind};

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
            }),
        };
        let shown = format!("{s:?} {:?}", s.oauth);
        for secret in ["hunter2", "secret-key", "secret-refresh"] {
            assert!(!shown.contains(secret), "{shown}");
        }
    }

    #[test]
    fn keyring_round_trips_and_rejects_wrong_passphrase() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("keyring.json");
        let ring = Keyring::new(&path, PassphraseProtector::new("correct horse"));
        let mut contents = ring.load().unwrap();
        contents.identity = Some(LocalIdentity {
            did: "did:a".into(),
            device: DeviceKeys::generate(),
            kind: DeviceKind::Full,
            name: "laptop".into(),
            account: Some(AccountKeys::generate()),
        });
        ring.save(&contents).unwrap();
        let loaded = ring.load().unwrap();
        assert_eq!(
            loaded.identity.unwrap().device.public(),
            contents.identity.unwrap().device.public()
        );
        assert_eq!(loaded.db_key, contents.db_key);
        assert!(
            Keyring::new(&path, PassphraseProtector::new("wrong"))
                .load()
                .is_err()
        );
    }
}
