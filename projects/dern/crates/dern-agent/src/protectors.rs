//! OS `KeyProtector` adapters, FIDO2 `hmac-secret` hardware unlock, and
//! multi-account [`AgentKeyringStore`].
//!
//! The Linux, Windows and FIDO2 adapters use process execution with `DERN_*`
//! environment scrubbing and stdin secret passing (no C libraries such as
//! `libudev` or `libdbus`). The macOS adapter calls the Security framework in
//! process, because an item created through `/usr/bin/security` trusts that
//! shared binary and so any same-user process. All of them expose
//! runner, store or driver traits for cross-platform unit testing.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use base64::engine::general_purpose::STANDARD as BASE64_STD;
use dern_core::crypto::{SymmetricKey, random};
use dern_core::encoding::{Bytes, Transcript, hex, sha256};
use dern_core::env_policy::is_dern_var;
use dern_core::{Error as CoreError, Result as CoreResult};
use dern_store::{
    AccountProfile, DeviceKeyProtector, KeyProtector, Keyring, KeyringContents,
    PassphraseProtector, sealed_scheme,
};
use hkdf::Hkdf;
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use crate::error::{AgentError, Result};
use crate::protocol::ProfileInfo;

const PROTECTOR_ENVELOPE_VERSION: u32 = 1;

/// Output captured from a subprocess executed by [`CommandRunner`].
#[derive(Debug, Clone)]
pub struct CommandOutput {
    /// Exit code (`0` on success).
    pub status_code: i32,
    /// Captured standard output, zeroized on drop.
    pub stdout: Zeroizing<Vec<u8>>,
    /// Captured standard error.
    pub stderr: String,
}

/// Abstraction over running OS helper CLIs (`secret-tool`,
/// `keyctl`, `powershell`, `fido2-assert`) so tests can mock subprocess I/O
/// deterministically on any host platform.
pub trait CommandRunner: Send + Sync {
    /// Runs `program` with `args`, optionally feeding `stdin_data` on standard
    /// input (then closing stdin) and returning captured stdout/stderr.
    fn run(&self, program: &str, args: &[&str], stdin_data: Option<&[u8]>)
    -> Result<CommandOutput>;
}

/// Default [`CommandRunner`] executing OS binaries with `DERN_*` variables
/// scrubbed from the child environment.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemCommandRunner;

impl CommandRunner for SystemCommandRunner {
    fn run(
        &self,
        program: &str,
        args: &[&str],
        stdin_data: Option<&[u8]>,
    ) -> Result<CommandOutput> {
        let mut cmd = std::process::Command::new(program);
        cmd.args(args)
            .stdin(if stdin_data.is_some() {
                std::process::Stdio::piped()
            } else {
                std::process::Stdio::null()
            })
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        for (k, _) in std::env::vars_os() {
            if is_dern_var(&k.to_string_lossy()) {
                cmd.env_remove(&k);
            }
        }
        let mut child = cmd
            .spawn()
            .map_err(|e| AgentError::Protector(format!("spawning {program}: {e}")))?;
        if let Some(input) = stdin_data
            && let Some(mut stdin) = child.stdin.take()
        {
            stdin
                .write_all(input)
                .map_err(|e| AgentError::Protector(format!("writing stdin to {program}: {e}")))?;
        }
        let out = child
            .wait_with_output()
            .map_err(|e| AgentError::Protector(format!("waiting for {program}: {e}")))?;
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_owned();
        let status_code = out.status.code().unwrap_or(-1);
        Ok(CommandOutput {
            status_code,
            stdout: Zeroizing::new(out.stdout),
            stderr,
        })
    }
}

#[derive(Serialize, Deserialize)]
struct WrappedPayloadEnvelope {
    version: u32,
    scheme: String,
    key_tag: Bytes,
    nonce: Bytes,
    ct: Bytes,
}

fn build_protector_aad(scheme: &str, scope: &str, key_tag: &[u8]) -> Transcript {
    let mut t = Transcript::new("dern/v3/protector");
    t.append_u64("version", u64::from(PROTECTOR_ENVELOPE_VERSION))
        .append_str("scheme", scheme)
        .append_str("scope", scope)
        .append("key_tag", key_tag);
    t
}

fn seal_with_key(scheme: &str, scope: &str, key: &SymmetricKey, plaintext: &[u8]) -> Vec<u8> {
    let tag = sha256(key.expose());
    let key_tag = &tag[..8];
    let aad = build_protector_aad(scheme, scope, key_tag);
    let (nonce, ct) = key.seal(aad.as_bytes(), plaintext);
    let env = WrappedPayloadEnvelope {
        version: PROTECTOR_ENVELOPE_VERSION,
        scheme: scheme.to_owned(),
        key_tag: Bytes::from(key_tag),
        nonce,
        ct,
    };
    serde_json::to_vec(&env).expect("envelope serializes")
}

fn open_with_key(
    scheme: &str,
    scope: &str,
    key: &SymmetricKey,
    sealed: &[u8],
) -> CoreResult<Zeroizing<Vec<u8>>> {
    let env: WrappedPayloadEnvelope =
        serde_json::from_slice(sealed).map_err(|e| CoreError::malformed("keyring", e))?;
    if env.version != PROTECTOR_ENVELOPE_VERSION {
        return Err(CoreError::malformed(
            "keyring",
            format!("unsupported protector envelope version {}", env.version),
        ));
    }
    if env.scheme != scheme {
        return Err(CoreError::Protocol(format!(
            "protector envelope scheme mismatch: expected {scheme}, got {}",
            env.scheme
        )));
    }
    let expected_tag = sha256(key.expose());
    if env.key_tag.as_slice() != &expected_tag[..8] {
        return Err(CoreError::Decrypt("keyring protector key mismatch"));
    }
    let aad = build_protector_aad(scheme, scope, env.key_tag.as_slice());
    key.open("keyring", &env.nonce, aad.as_bytes(), env.ct.as_slice())
}

fn decode_hex_key_32(raw_utf8: &[u8]) -> CoreResult<SymmetricKey> {
    let text = Zeroizing::new(
        std::str::from_utf8(raw_utf8)
            .map_err(|_| CoreError::malformed("protector key", "non-UTF8 key material"))?
            .trim()
            .to_owned(),
    );
    if text.len() != 64 {
        return Err(CoreError::malformed(
            "protector key",
            format!("expected 64 hex chars (32 bytes), got {} chars", text.len()),
        ));
    }
    let mut arr = Zeroizing::new([0u8; 32]);
    for (i, chunk) in text.as_bytes().as_chunks::<2>().0.iter().enumerate() {
        let s = std::str::from_utf8(chunk)
            .map_err(|_| CoreError::malformed("protector key", "invalid hex UTF-8"))?;
        arr[i] = u8::from_str_radix(s, 16).map_err(|e| CoreError::malformed("protector key", e))?;
    }
    Ok(SymmetricKey::from_bytes(*arr))
}

fn sanitize_identifier(s: &str, what: &'static str) -> Result<String> {
    let trimmed = s.trim();
    if trimmed.is_empty()
        || trimmed.len() > 128
        || !trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b':' | b'@'))
    {
        return Err(AgentError::InvalidRequest(format!(
            "invalid {what} identifier"
        )));
    }
    Ok(trimmed.to_owned())
}

fn core_err(e: AgentError) -> CoreError {
    match e {
        AgentError::Core(c) => c,
        AgentError::Unauthorized(msg) => CoreError::NotAuthorized(msg),
        AgentError::NotFound(msg) => CoreError::NotFound(msg),
        other => CoreError::port("protector", other),
    }
}

fn is_auth_failure_text(stderr: &str) -> bool {
    let lower = stderr.to_ascii_lowercase();
    [
        "auth",
        "unauthorized",
        "permission denied",
        "access denied",
        "denied",
        "locked",
        "dismissed",
        "cancel",
        "user verification",
        "pin",
        "uv ",
        "fido_err_pin",
        "fido_err_uv",
        "cryptographicexception",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

/// macOS Keychain protector backed by the Security framework, called in
/// process so the keychain item is bound to Dern rather than to a shared CLI.
pub mod macos {
    use super::{
        AgentError, Arc, CoreError, CoreResult, KeyProtector, Mutex, Result, SymmetricKey, Zeroize,
        Zeroizing, core_err, decode_hex_key_32, hex, open_with_key, sanitize_identifier,
        seal_with_key,
    };

    /// Keyring scheme identifier for [`MacOsKeychainProtector`].
    pub const SCHEME: &str = "macos-keychain-xchacha20poly1305";

    /// Suffix of the keychain service under which Dern stores its own item,
    /// kept apart from the items older versions wrote with `/usr/bin/security`.
    const BOUND_SERVICE_SUFFIX: &str = ".bound";

    /// Keychain that holds the item Dern creates itself.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
    pub enum BoundKeychain {
        /// The data protection keychain, behind a user-presence access
        /// control (Touch ID or the login password on every read). Only an
        /// app signed with a keychain entitlement may use it; without one the
        /// store returns [`AgentError::Unsupported`].
        UserPresence,
        /// The login (file-based) keychain. The item is created in process,
        /// so its access list trusts only the Dern binary that created it.
        Login,
    }

    /// Keychain item storage behind [`MacOsKeychainProtector`].
    pub trait KeychainStore: Send + Sync {
        /// Reads the item Dern added with [`Self::add_bound`], or `None`.
        fn read_bound(
            &self,
            service: &str,
            account: &str,
            keychain: BoundKeychain,
        ) -> Result<Option<Zeroizing<Vec<u8>>>>;

        /// Adds a new item holding `secret`. Fails if an item already
        /// exists, so Dern never takes over an item, or its access list,
        /// that another process created.
        fn add_bound(
            &self,
            service: &str,
            account: &str,
            secret: &[u8],
            keychain: BoundKeychain,
        ) -> Result<()>;

        /// Deletes the item, if there is one.
        fn delete_bound(&self, service: &str, account: &str, keychain: BoundKeychain)
        -> Result<()>;

        /// Reads an item that older versions wrote with `/usr/bin/security`.
        fn read_legacy(&self, service: &str, account: &str) -> Result<Option<Zeroizing<Vec<u8>>>>;

        /// Deletes the item that older versions wrote with `/usr/bin/security`.
        fn delete_legacy(&self, service: &str, account: &str) -> Result<()>;
    }

    /// [`KeychainStore`] on the macOS Security framework.
    ///
    /// Items are created in process, so macOS trusts only this binary to read
    /// them; any other process, `/usr/bin/security` included, gets a prompt
    /// that names itself. With user presence the item lives in the data
    /// protection keychain behind a `SecAccessControl` user-presence check.
    #[derive(Debug, Default, Clone, Copy)]
    pub struct SystemKeychain;

    #[cfg(target_os = "macos")]
    mod system {
        use security_framework::access_control::{ProtectionMode, SecAccessControl};
        use security_framework::base::Error as SecurityError;
        use security_framework::os::macos::keychain::SecKeychain;
        use security_framework::passwords::{
            AccessControlOptions, PasswordOptions, delete_generic_password_options,
            generic_password, set_generic_password_options,
        };

        use super::{AgentError, BoundKeychain, Result, Zeroizing};

        /// `errSecItemNotFound`.
        const ITEM_NOT_FOUND: i32 = -25300;

        /// `errSecMissingEntitlement`: the data protection keychain needs a
        /// `keychain-access-groups` or `application-identifier` entitlement,
        /// which only a signed app has.
        const MISSING_ENTITLEMENT: i32 = -34018;

        fn options(service: &str, account: &str, keychain: BoundKeychain) -> PasswordOptions {
            let mut options = PasswordOptions::new_generic_password(service, account);
            if keychain == BoundKeychain::UserPresence {
                options.use_protected_keychain();
            }
            options
        }

        #[cfg(target_os = "macos")]
        const USER_CANCELED: i32 = -128;
        #[cfg(target_os = "macos")]
        const AUTH_FAILED: i32 = -25293;
        #[cfg(target_os = "macos")]
        const INTERACTION_NOT_ALLOWED: i32 = -25308;

        fn protector_error(action: &str, error: SecurityError) -> AgentError {
            if error.code() == MISSING_ENTITLEMENT {
                return AgentError::Unsupported(format!(
                    "macOS Keychain {action}: the data protection keychain needs a keychain \
                     entitlement this build does not have"
                ));
            }
            if matches!(
                error.code(),
                USER_CANCELED | AUTH_FAILED | INTERACTION_NOT_ALLOWED
            ) {
                return AgentError::Unauthorized(format!(
                    "macOS Keychain {action} authentication failed ({}): {}",
                    error.code(),
                    error.message().unwrap_or_default()
                ));
            }
            AgentError::Protector(format!(
                "macOS Keychain {action} failed ({}): {}",
                error.code(),
                error.message().unwrap_or_default()
            ))
        }

        fn read(options: PasswordOptions) -> Result<Option<Zeroizing<Vec<u8>>>> {
            match generic_password(options) {
                Ok(secret) => Ok(Some(Zeroizing::new(secret))),
                Err(error) if error.code() == ITEM_NOT_FOUND => Ok(None),
                Err(error) => Err(protector_error("lookup", error)),
            }
        }

        fn delete(options: PasswordOptions) -> Result<()> {
            match delete_generic_password_options(options) {
                Err(error) if error.code() != ITEM_NOT_FOUND => {
                    Err(protector_error("delete", error))
                }
                _ => Ok(()),
            }
        }

        pub(super) fn read_bound(
            service: &str,
            account: &str,
            keychain: BoundKeychain,
        ) -> Result<Option<Zeroizing<Vec<u8>>>> {
            read(options(service, account, keychain))
        }

        pub(super) fn add_bound(
            service: &str,
            account: &str,
            secret: &[u8],
            keychain: BoundKeychain,
        ) -> Result<()> {
            match keychain {
                BoundKeychain::UserPresence => {
                    // Only apps in Dern's access group reach this item, so no
                    // other app can have created it.
                    let mut item = options(service, account, keychain);
                    let access = SecAccessControl::create_with_protection(
                        Some(ProtectionMode::AccessibleWhenUnlockedThisDeviceOnly),
                        AccessControlOptions::USER_PRESENCE.bits(),
                    )
                    .map_err(|error| protector_error("access control", error))?;
                    item.set_access_control(access);
                    set_generic_password_options(secret, item)
                        .map_err(|error| protector_error("store", error))
                }
                BoundKeychain::Login => {
                    // `SecKeychainAddGenericPassword` only adds: it fails with
                    // `errSecDuplicateItem` instead of updating an item, and
                    // keeping its access list, that another process created.
                    SecKeychain::default()
                        .and_then(|keychain| {
                            keychain.add_generic_password(service, account, secret)
                        })
                        .map_err(|error| protector_error("store", error))
                }
            }
        }

        pub(super) fn delete_bound(
            service: &str,
            account: &str,
            keychain: BoundKeychain,
        ) -> Result<()> {
            delete(options(service, account, keychain))
        }

        pub(super) fn read_legacy(
            service: &str,
            account: &str,
        ) -> Result<Option<Zeroizing<Vec<u8>>>> {
            read(PasswordOptions::new_generic_password(service, account))
        }

        pub(super) fn delete_legacy(service: &str, account: &str) -> Result<()> {
            delete(PasswordOptions::new_generic_password(service, account))
        }
    }

    #[cfg(not(target_os = "macos"))]
    mod system {
        use super::{AgentError, BoundKeychain, Result, Zeroizing};

        fn unsupported() -> AgentError {
            AgentError::Unsupported("the macOS Keychain is only available on macOS".into())
        }

        pub(super) fn read_bound(
            _service: &str,
            _account: &str,
            _keychain: BoundKeychain,
        ) -> Result<Option<Zeroizing<Vec<u8>>>> {
            Err(unsupported())
        }

        pub(super) fn add_bound(
            _service: &str,
            _account: &str,
            _secret: &[u8],
            _keychain: BoundKeychain,
        ) -> Result<()> {
            Err(unsupported())
        }

        pub(super) fn delete_bound(
            _service: &str,
            _account: &str,
            _keychain: BoundKeychain,
        ) -> Result<()> {
            Err(unsupported())
        }

        pub(super) fn read_legacy(
            _service: &str,
            _account: &str,
        ) -> Result<Option<Zeroizing<Vec<u8>>>> {
            Err(unsupported())
        }

        pub(super) fn delete_legacy(_service: &str, _account: &str) -> Result<()> {
            Err(unsupported())
        }
    }

    impl KeychainStore for SystemKeychain {
        fn read_bound(
            &self,
            service: &str,
            account: &str,
            keychain: BoundKeychain,
        ) -> Result<Option<Zeroizing<Vec<u8>>>> {
            system::read_bound(service, account, keychain)
        }

        fn add_bound(
            &self,
            service: &str,
            account: &str,
            secret: &[u8],
            keychain: BoundKeychain,
        ) -> Result<()> {
            system::add_bound(service, account, secret, keychain)
        }

        fn delete_bound(
            &self,
            service: &str,
            account: &str,
            keychain: BoundKeychain,
        ) -> Result<()> {
            system::delete_bound(service, account, keychain)
        }

        fn read_legacy(&self, service: &str, account: &str) -> Result<Option<Zeroizing<Vec<u8>>>> {
            system::read_legacy(service, account)
        }

        fn delete_legacy(&self, service: &str, account: &str) -> Result<()> {
            system::delete_legacy(service, account)
        }
    }

    /// Keychains [`MacOsKeychainProtector`] may store its key in, best first.
    ///
    /// With user presence only the data protection keychain qualifies: a key
    /// stored anywhere else would silently lose the user-presence check.
    pub(crate) fn storage_keychains(require_user_presence: bool) -> &'static [BoundKeychain] {
        if require_user_presence {
            &[BoundKeychain::UserPresence]
        } else {
            &[BoundKeychain::Login]
        }
    }

    /// Keychains [`MacOsKeychainProtector`] reads its key from, best first.
    ///
    /// With user presence the login keychain is read too, so a key an earlier
    /// build left there moves behind user presence once it opens the keyring.
    /// It is never used while the user-presence keychain is unavailable.
    pub(crate) fn lookup_keychains(require_user_presence: bool) -> &'static [BoundKeychain] {
        if require_user_presence {
            &[BoundKeychain::UserPresence, BoundKeychain::Login]
        } else {
            &[BoundKeychain::Login]
        }
    }

    /// The error for a protector configured with user presence when the
    /// user-presence keychain cannot be used, with the reason macOS gave.
    pub(crate) fn user_presence_unavailable(reason: &str) -> AgentError {
        AgentError::Unsupported(format!(
            "Touch ID (macOS Keychain user presence) is unavailable: {reason}. Dern refuses to \
             store or use the keyring key without user presence; use a signed Dern build with a \
             keychain entitlement, or choose another protector such as a passphrase"
        ))
    }

    /// Where [`MacOsKeychainProtector`] found its key.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum KeySource {
        Bound(BoundKeychain),
        Legacy,
    }

    /// Wraps a random 32-byte keyring key stored inside the macOS Keychain.
    ///
    /// The protector never adopts a key it did not create: sealing without a
    /// key that has already opened this keyring writes a fresh key, replacing
    /// any item a same-user process may have planted, and a key found in the
    /// keychain is used (and moved to a better item) only once it opens the
    /// keyring.
    pub struct MacOsKeychainProtector {
        service: String,
        account: String,
        require_user_presence: bool,
        store: Arc<dyn KeychainStore>,
        cached_key: Mutex<Option<SymmetricKey>>,
    }

    impl MacOsKeychainProtector {
        /// Creates a new macOS Keychain protector for `(service, account)`.
        ///
        /// With `require_user_presence`, the key lives in the data protection
        /// keychain and macOS asks for Touch ID or the login password every
        /// time it is read. That keychain needs a signed app with a keychain
        /// entitlement; without one the protector fails closed: sealing and
        /// opening return [`AgentError::Unsupported`] saying why, and the key
        /// is never stored or used without the user-presence check. Without
        /// `require_user_presence` the key lives in the login keychain,
        /// readable without a prompt only by this binary.
        pub fn new(
            service: impl Into<String>,
            account: impl Into<String>,
            require_user_presence: bool,
        ) -> Result<Self> {
            Self::with_store(
                service,
                account,
                require_user_presence,
                Arc::new(SystemKeychain),
            )
        }

        /// Creates a macOS Keychain protector using a custom [`KeychainStore`]
        /// (for unit tests).
        pub fn with_store(
            service: impl Into<String>,
            account: impl Into<String>,
            require_user_presence: bool,
            store: Arc<dyn KeychainStore>,
        ) -> Result<Self> {
            let service = sanitize_identifier(&service.into(), "keychain service")?;
            let account = sanitize_identifier(&account.into(), "keychain account")?;
            Ok(Self {
                service,
                account,
                require_user_presence,
                store,
                cached_key: Mutex::new(None),
            })
        }

        /// Clears any in-memory cached 32-byte wrapping key.
        pub fn clear_cached_key(&self) {
            if let Ok(mut guard) = self.cached_key.lock()
                && let Some(mut k) = guard.take()
            {
                k.zeroize();
            }
        }

        fn scope(&self) -> String {
            format!("{}:{}", self.service, self.account)
        }

        fn bound_service(&self) -> String {
            format!("{}{BOUND_SERVICE_SUFFIX}", self.service)
        }

        fn cached(&self) -> Option<SymmetricKey> {
            self.cached_key.lock().ok().and_then(|guard| guard.clone())
        }

        fn cache(&self, key: &SymmetricKey) {
            if let Ok(mut guard) = self.cached_key.lock() {
                *guard = Some(key.clone());
            }
        }

        /// Reads the key from the first keychain that holds it, then from the
        /// item older versions left. Fails closed when user presence is
        /// required and its keychain is unavailable, rather than using a key
        /// stored without it.
        fn find_key(&self) -> Result<Option<(SymmetricKey, KeySource)>> {
            let bound_service = self.bound_service();
            for &keychain in lookup_keychains(self.require_user_presence) {
                match self
                    .store
                    .read_bound(&bound_service, &self.account, keychain)
                {
                    Ok(Some(raw)) => {
                        return Ok(Some((decode_hex_key_32(&raw)?, KeySource::Bound(keychain))));
                    }
                    Err(AgentError::Unsupported(reason))
                        if keychain == BoundKeychain::UserPresence =>
                    {
                        return Err(user_presence_unavailable(&reason));
                    }
                    Ok(None) | Err(AgentError::Unsupported(_)) => {}
                    Err(error) => return Err(error),
                }
            }
            let Some(raw) = self.store.read_legacy(&self.service, &self.account)? else {
                return Ok(None);
            };
            Ok(Some((decode_hex_key_32(&raw)?, KeySource::Legacy)))
        }

        /// Replaces the bound item in `keychain` with one Dern adds itself.
        fn replace_bound(&self, keychain: BoundKeychain, secret: &[u8]) -> Result<()> {
            let bound_service = self.bound_service();
            self.store
                .delete_bound(&bound_service, &self.account, keychain)?;
            self.store
                .add_bound(&bound_service, &self.account, secret, keychain)
        }

        /// Stores `key` in the best keychain allowed for this protector. When
        /// the key came from `source`, it stays there if that keychain is
        /// allowed, and is otherwise moved and the old item deleted. With
        /// user presence, an unavailable user-presence keychain is an error:
        /// the key is never stored without the presence requirement.
        fn store_key(&self, key: &SymmetricKey, source: Option<KeySource>) -> Result<()> {
            let hex_key = Zeroizing::new(hex(key.expose()));
            let mut unsupported = None;
            for &keychain in storage_keychains(self.require_user_presence) {
                if source == Some(KeySource::Bound(keychain)) {
                    return Ok(());
                }
                match self.replace_bound(keychain, hex_key.as_bytes()) {
                    Ok(()) => {
                        return match source {
                            Some(KeySource::Legacy) => {
                                self.store.delete_legacy(&self.service, &self.account)
                            }
                            Some(KeySource::Bound(old)) => {
                                self.store
                                    .delete_bound(&self.bound_service(), &self.account, old)
                            }
                            None => Ok(()),
                        };
                    }
                    Err(AgentError::Unsupported(reason))
                        if keychain == BoundKeychain::UserPresence =>
                    {
                        return Err(user_presence_unavailable(&reason));
                    }
                    Err(AgentError::Unsupported(message)) => unsupported = Some(message),
                    Err(error) => return Err(error),
                }
            }
            Err(AgentError::Unsupported(unsupported.unwrap_or_else(|| {
                "no macOS Keychain is available for the keyring key".into()
            })))
        }
    }

    impl Drop for MacOsKeychainProtector {
        fn drop(&mut self) {
            self.clear_cached_key();
        }
    }

    impl KeyProtector for MacOsKeychainProtector {
        fn scheme(&self) -> &'static str {
            SCHEME
        }

        fn seal(&self, plaintext: &[u8]) -> CoreResult<Vec<u8>> {
            // Reuse only a key that opened this keyring or that this
            // protector wrote. Otherwise write a fresh one: an item found in
            // the keychain may have been planted by another process.
            let key = if let Some(key) = self.cached() {
                key
            } else {
                let fresh = SymmetricKey::generate();
                self.store_key(&fresh, None).map_err(core_err)?;
                self.cache(&fresh);
                fresh
            };
            Ok(seal_with_key(SCHEME, &self.scope(), &key, plaintext))
        }

        fn open(&self, sealed: &[u8]) -> CoreResult<Zeroizing<Vec<u8>>> {
            let (key, source) = self
                .find_key()
                .map_err(core_err)?
                .ok_or_else(|| CoreError::NotFound("macOS Keychain item".into()))?;
            let plaintext = open_with_key(SCHEME, &self.scope(), &key, sealed)?;
            // The key opened the keyring, so it is the one Dern sealed with:
            // move it out of an item older versions left, or into the user
            // presence keychain once this build can use it.
            self.store_key(&key, Some(source)).map_err(core_err)?;
            self.cache(&key);
            Ok(plaintext)
        }
    }

    #[cfg(test)]
    mod tests {
        use super::{
            AgentError, BoundKeychain, lookup_keychains, storage_keychains,
            user_presence_unavailable,
        };

        #[test]
        fn user_presence_stores_only_in_the_user_presence_keychain() {
            assert_eq!(storage_keychains(true), [BoundKeychain::UserPresence]);
            assert_eq!(storage_keychains(false), [BoundKeychain::Login]);
        }

        #[test]
        fn user_presence_reads_the_user_presence_keychain_first() {
            assert_eq!(
                lookup_keychains(true),
                [BoundKeychain::UserPresence, BoundKeychain::Login]
            );
            assert_eq!(lookup_keychains(false), [BoundKeychain::Login]);
        }

        #[test]
        fn user_presence_unavailable_explains_the_reason_and_the_way_out() {
            let AgentError::Unsupported(message) = user_presence_unavailable("missing entitlement")
            else {
                panic!("expected an unsupported error");
            };
            assert!(message.contains("missing entitlement"));
            assert!(message.contains("refuses to store or use the keyring key"));
            assert!(message.contains("passphrase"));
        }
    }
}

/// Linux Secret Service (`secret-tool`) and kernel session keyring (`keyctl`)
/// protector (zero `libdbus` C linking).
pub mod linux {
    use super::{
        AgentError, Arc, CommandRunner, CoreError, CoreResult, KeyProtector, Mutex, Result,
        SymmetricKey, SystemCommandRunner, Zeroize, Zeroizing, core_err, decode_hex_key_32, hex,
        open_with_key, sanitize_identifier, seal_with_key,
    };

    /// Keyring scheme identifier for [`LinuxSecretServiceProtector`].
    pub const SCHEME: &str = "linux-secret-service-xchacha20poly1305";

    /// Which Linux credential backend to invoke.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
    pub enum LinuxKeyringBackend {
        /// Prefer `secret-tool` (Freedesktop Secret Service), falling back to `keyctl`.
        #[default]
        Auto,
        /// Freedesktop Secret Service via `secret-tool`.
        SecretTool,
        /// Linux kernel session keyring via `keyctl`.
        Keyctl,
    }

    /// Wraps a random 32-byte keyring key stored via `secret-tool` or `keyctl`.
    pub struct LinuxSecretServiceProtector {
        service: String,
        account: String,
        backend: LinuxKeyringBackend,
        runner: Arc<dyn CommandRunner>,
        cached_key: Mutex<Option<SymmetricKey>>,
    }

    impl LinuxSecretServiceProtector {
        /// Creates a new Linux Secret Service / keyctl protector.
        pub fn new(
            service: impl Into<String>,
            account: impl Into<String>,
            backend: LinuxKeyringBackend,
        ) -> Result<Self> {
            Self::with_runner(service, account, backend, Arc::new(SystemCommandRunner))
        }

        /// Creates a protector with a custom [`CommandRunner`] (for unit tests).
        pub fn with_runner(
            service: impl Into<String>,
            account: impl Into<String>,
            backend: LinuxKeyringBackend,
            runner: Arc<dyn CommandRunner>,
        ) -> Result<Self> {
            let service = sanitize_identifier(&service.into(), "secret-service service")?;
            let account = sanitize_identifier(&account.into(), "secret-service account")?;
            Ok(Self {
                service,
                account,
                backend,
                runner,
                cached_key: Mutex::new(None),
            })
        }

        /// Clears any in-memory cached 32-byte wrapping key.
        pub fn clear_cached_key(&self) {
            if let Ok(mut guard) = self.cached_key.lock()
                && let Some(mut k) = guard.take()
            {
                k.zeroize();
            }
        }

        fn scope(&self) -> String {
            format!("{}:{}", self.service, self.account)
        }

        fn keyctl_desc(&self) -> String {
            format!("{}:{}", self.service, self.account)
        }

        fn lookup_secret_tool(&self) -> Result<Option<SymmetricKey>> {
            let out = self.runner.run(
                "secret-tool",
                &["lookup", "service", &self.service, "account", &self.account],
                None,
            )?;
            if out.status_code == 0 {
                let text = std::str::from_utf8(&out.stdout)
                    .map_err(|_| AgentError::Protector("non-UTF8 secret-tool output".into()))?;
                if text.trim().is_empty() {
                    return Ok(None);
                }
                return Ok(Some(decode_hex_key_32(&out.stdout)?));
            }
            if out.status_code == 1 && out.stderr.is_empty() {
                return Ok(None);
            }
            if super::is_auth_failure_text(&out.stderr) {
                return Err(AgentError::Unauthorized(format!(
                    "secret-tool lookup denied ({}): {}",
                    out.status_code, out.stderr
                )));
            }
            Err(AgentError::Protector(format!(
                "secret-tool lookup failed ({}): {}",
                out.status_code, out.stderr
            )))
        }

        fn store_secret_tool(&self, key: &SymmetricKey) -> Result<()> {
            let label = format!("Dern Keyring ({})", self.account);
            let hex_key = Zeroizing::new(hex(key.expose()));
            let out = self.runner.run(
                "secret-tool",
                &[
                    "store",
                    "--label",
                    &label,
                    "service",
                    &self.service,
                    "account",
                    &self.account,
                ],
                Some(hex_key.as_bytes()),
            )?;
            if out.status_code != 0 {
                return Err(AgentError::Protector(format!(
                    "secret-tool store failed ({}): {}",
                    out.status_code, out.stderr
                )));
            }
            Ok(())
        }

        fn lookup_keyctl(&self) -> Result<Option<SymmetricKey>> {
            let desc = self.keyctl_desc();
            let search = self
                .runner
                .run("keyctl", &["search", "@s", "user", &desc], None)?;
            if search.status_code != 0 {
                if search.stderr.contains("Key has been revoked")
                    || search.stderr.contains("Required key not available")
                    || search.status_code == 1
                {
                    return Ok(None);
                }
                return Err(AgentError::Protector(format!(
                    "keyctl search failed ({}): {}",
                    search.status_code, search.stderr
                )));
            }
            let key_id = String::from_utf8_lossy(&search.stdout).trim().to_owned();
            if key_id.is_empty()
                || !key_id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            {
                return Err(AgentError::Protector("invalid keyctl key id".into()));
            }
            let piped = self.runner.run("keyctl", &["pipe", &key_id], None)?;
            if piped.status_code != 0 {
                if super::is_auth_failure_text(&piped.stderr) {
                    return Err(AgentError::Unauthorized(format!(
                        "keyctl pipe denied ({}): {}",
                        piped.status_code, piped.stderr
                    )));
                }
                return Err(AgentError::Protector(format!(
                    "keyctl pipe failed ({}): {}",
                    piped.status_code, piped.stderr
                )));
            }
            Ok(Some(decode_hex_key_32(&piped.stdout)?))
        }

        fn store_keyctl(&self, key: &SymmetricKey) -> Result<()> {
            let desc = self.keyctl_desc();
            let hex_key = Zeroizing::new(hex(key.expose()));
            let out = self.runner.run(
                "keyctl",
                &["padd", "user", &desc, "@s"],
                Some(hex_key.as_bytes()),
            )?;
            if out.status_code != 0 {
                return Err(AgentError::Protector(format!(
                    "keyctl padd failed ({}): {}",
                    out.status_code, out.stderr
                )));
            }
            Ok(())
        }

        fn load_key(&self) -> Result<Option<SymmetricKey>> {
            match self.backend {
                LinuxKeyringBackend::SecretTool => self.lookup_secret_tool(),
                LinuxKeyringBackend::Keyctl => self.lookup_keyctl(),
                LinuxKeyringBackend::Auto => match self.lookup_secret_tool() {
                    Ok(Some(k)) => Ok(Some(k)),
                    Ok(None) => Ok(self.lookup_keyctl().unwrap_or(None)),
                    Err(st_err) => self.lookup_keyctl().or(Err(st_err)),
                },
            }
        }

        fn store_key(&self, key: &SymmetricKey) -> Result<()> {
            match self.backend {
                LinuxKeyringBackend::SecretTool => self.store_secret_tool(key),
                LinuxKeyringBackend::Keyctl => self.store_keyctl(key),
                LinuxKeyringBackend::Auto => self
                    .store_secret_tool(key)
                    .or_else(|_| self.store_keyctl(key)),
            }
        }

        fn ensure_key(&self) -> Result<SymmetricKey> {
            if let Ok(guard) = self.cached_key.lock()
                && let Some(k) = guard.as_ref()
            {
                return Ok(k.clone());
            }
            let key = if let Some(k) = self.load_key()? {
                k
            } else {
                let fresh = SymmetricKey::generate();
                self.store_key(&fresh)?;
                fresh
            };
            if let Ok(mut guard) = self.cached_key.lock() {
                *guard = Some(key.clone());
            }
            Ok(key)
        }
    }

    impl Drop for LinuxSecretServiceProtector {
        fn drop(&mut self) {
            self.clear_cached_key();
        }
    }

    impl KeyProtector for LinuxSecretServiceProtector {
        fn scheme(&self) -> &'static str {
            SCHEME
        }

        fn seal(&self, plaintext: &[u8]) -> CoreResult<Vec<u8>> {
            let key = self.ensure_key().map_err(core_err)?;
            Ok(seal_with_key(SCHEME, &self.scope(), &key, plaintext))
        }

        fn open(&self, sealed: &[u8]) -> CoreResult<Zeroizing<Vec<u8>>> {
            let key = self
                .load_key()
                .map_err(core_err)?
                .ok_or_else(|| CoreError::NotFound("Linux secret-service keyring item".into()))?;
            if let Ok(mut guard) = self.cached_key.lock() {
                *guard = Some(key.clone());
            }
            open_with_key(SCHEME, &self.scope(), &key, sealed)
        }
    }
}

/// Windows DPAPI protector via `PowerShell` `ProtectedData` (`CurrentUser`
/// scope, zero C linking).
pub mod windows {
    use base64::Engine as _;

    use super::{
        AgentError, Arc, BASE64_STD, Bytes, CommandRunner, CoreError, CoreResult, Deserialize,
        KeyProtector, Mutex, PROTECTOR_ENVELOPE_VERSION, Result, Serialize, SymmetricKey,
        SystemCommandRunner, Transcript, Zeroize, Zeroizing, core_err, sanitize_identifier,
    };

    /// Keyring scheme identifier for [`WindowsDpapiProtector`].
    pub const SCHEME: &str = "windows-dpapi-xchacha20poly1305";

    #[derive(Serialize, Deserialize)]
    struct DpapiEnvelope {
        version: u32,
        scheme: String,
        scope: String,
        wrapped_key_b64: String,
        nonce: Bytes,
        ct: Bytes,
    }

    /// Protects a random 32-byte keyring key with Windows DPAPI
    /// (`DataProtectionScope::CurrentUser`) and optional domain-separated
    /// entropy.
    pub struct WindowsDpapiProtector {
        scope_label: String,
        entropy: Zeroizing<Vec<u8>>,
        runner: Arc<dyn CommandRunner>,
        cached_state: Mutex<Option<(SymmetricKey, String)>>,
    }

    impl WindowsDpapiProtector {
        /// Creates a new Windows DPAPI protector bound to `scope_label`.
        pub fn new(scope_label: impl Into<String>, entropy: Option<&[u8]>) -> Result<Self> {
            Self::with_runner(scope_label, entropy, Arc::new(SystemCommandRunner))
        }

        /// Creates a Windows DPAPI protector using a custom [`CommandRunner`]
        /// (for unit tests).
        pub fn with_runner(
            scope_label: impl Into<String>,
            entropy: Option<&[u8]>,
            runner: Arc<dyn CommandRunner>,
        ) -> Result<Self> {
            let scope_label = sanitize_identifier(&scope_label.into(), "DPAPI scope")?;
            let mut ent = Vec::from(b"dern/v3/windows-dpapi/".as_slice());
            ent.extend_from_slice(scope_label.as_bytes());
            if let Some(extra) = entropy {
                ent.push(b'/');
                ent.extend_from_slice(extra);
            }
            Ok(Self {
                scope_label,
                entropy: Zeroizing::new(ent),
                runner,
                cached_state: Mutex::new(None),
            })
        }

        /// Clears any in-memory cached 32-byte wrapping key.
        pub fn clear_cached_key(&self) {
            if let Ok(mut guard) = self.cached_state.lock()
                && let Some((mut k, mut wrapped)) = guard.take()
            {
                k.zeroize();
                wrapped.zeroize();
            }
        }

        fn dpapi_protect(&self, raw_key: &[u8; 32]) -> Result<String> {
            let payload_b64 = Zeroizing::new(BASE64_STD.encode(raw_key));
            let entropy_b64 = Zeroizing::new(BASE64_STD.encode(self.entropy.as_slice()));
            let stdin_json = Zeroizing::new(
                serde_json::json!({
                    "data": payload_b64.as_str(),
                    "entropy": entropy_b64.as_str(),
                })
                .to_string(),
            );
            let script = "\
                Add-Type -AssemblyName System.Security; \
                $raw = [Console]::In.ReadToEnd() | ConvertFrom-Json; \
                $bytes = [Convert]::FromBase64String($raw.data); \
                $ent = [Convert]::FromBase64String($raw.entropy); \
                $enc = [System.Security.Cryptography.ProtectedData]::Protect(\
                    $bytes, $ent, [System.Security.Cryptography.DataProtectionScope]::CurrentUser); \
                [Console]::Out.Write([Convert]::ToBase64String($enc))";
            let out = self.runner.run(
                "powershell.exe",
                &["-NoProfile", "-NonInteractive", "-Command", script],
                Some(stdin_json.as_bytes()),
            )?;
            if out.status_code != 0 {
                return Err(AgentError::Protector(format!(
                    "Windows DPAPI Protect failed ({}): {}",
                    out.status_code, out.stderr
                )));
            }
            let wrapped = String::from_utf8(out.stdout.to_vec())
                .map_err(|_| AgentError::Protector("non-UTF8 DPAPI output".into()))?
                .trim()
                .to_owned();
            if wrapped.is_empty() {
                return Err(AgentError::Protector("empty DPAPI Protect output".into()));
            }
            Ok(wrapped)
        }

        fn dpapi_unprotect(&self, wrapped_b64: &str) -> Result<SymmetricKey> {
            let entropy_b64 = Zeroizing::new(BASE64_STD.encode(self.entropy.as_slice()));
            let stdin_json = Zeroizing::new(
                serde_json::json!({
                    "data": wrapped_b64,
                    "entropy": entropy_b64.as_str(),
                })
                .to_string(),
            );
            let script = "\
                Add-Type -AssemblyName System.Security; \
                $raw = [Console]::In.ReadToEnd() | ConvertFrom-Json; \
                $bytes = [Convert]::FromBase64String($raw.data); \
                $ent = [Convert]::FromBase64String($raw.entropy); \
                $dec = [System.Security.Cryptography.ProtectedData]::Unprotect(\
                    $bytes, $ent, [System.Security.Cryptography.DataProtectionScope]::CurrentUser); \
                [Console]::Out.Write([Convert]::ToBase64String($dec))";
            let out = self.runner.run(
                "powershell.exe",
                &["-NoProfile", "-NonInteractive", "-Command", script],
                Some(stdin_json.as_bytes()),
            )?;
            if out.status_code != 0 {
                return Err(AgentError::Unauthorized(format!(
                    "Windows DPAPI Unprotect failed ({}): {}",
                    out.status_code, out.stderr
                )));
            }
            let b64 = Zeroizing::new(
                String::from_utf8(out.stdout.to_vec())
                    .map_err(|_| AgentError::Protector("non-UTF8 DPAPI Unprotect output".into()))?
                    .trim()
                    .to_owned(),
            );
            let raw = Zeroizing::new(
                BASE64_STD
                    .decode(b64.as_bytes())
                    .map_err(|e| AgentError::Protector(format!("invalid DPAPI base64: {e}")))?,
            );
            if raw.len() != 32 {
                return Err(AgentError::Protector(format!(
                    "expected 32 unwrapped DPAPI key bytes, got {}",
                    raw.len()
                )));
            }
            let mut key = Zeroizing::new([0u8; 32]);
            key.copy_from_slice(&raw);
            Ok(SymmetricKey::from_bytes(*key))
        }

        fn ensure_key(&self) -> Result<(SymmetricKey, String)> {
            if let Ok(guard) = self.cached_state.lock()
                && let Some(pair) = guard.as_ref()
            {
                return Ok(pair.clone());
            }
            let key = SymmetricKey::generate();
            let wrapped = self.dpapi_protect(key.expose())?;
            if let Ok(mut guard) = self.cached_state.lock() {
                *guard = Some((key.clone(), wrapped.clone()));
            }
            Ok((key, wrapped))
        }
    }

    impl Drop for WindowsDpapiProtector {
        fn drop(&mut self) {
            self.clear_cached_key();
        }
    }

    impl KeyProtector for WindowsDpapiProtector {
        fn scheme(&self) -> &'static str {
            SCHEME
        }

        fn seal(&self, plaintext: &[u8]) -> CoreResult<Vec<u8>> {
            let (key, wrapped_key_b64) = self.ensure_key().map_err(core_err)?;
            let mut t = Transcript::new("dern/v3/protector/dpapi");
            t.append_u64("version", u64::from(PROTECTOR_ENVELOPE_VERSION))
                .append_str("scheme", SCHEME)
                .append_str("scope", &self.scope_label)
                .append_str("wrapped", &wrapped_key_b64);
            let (nonce, ct) = key.seal(t.as_bytes(), plaintext);
            let env = DpapiEnvelope {
                version: PROTECTOR_ENVELOPE_VERSION,
                scheme: SCHEME.to_owned(),
                scope: self.scope_label.clone(),
                wrapped_key_b64,
                nonce,
                ct,
            };
            Ok(serde_json::to_vec(&env).expect("DPAPI envelope serializes"))
        }

        fn open(&self, sealed: &[u8]) -> CoreResult<Zeroizing<Vec<u8>>> {
            let env: DpapiEnvelope =
                serde_json::from_slice(sealed).map_err(|e| CoreError::malformed("keyring", e))?;
            if env.version != PROTECTOR_ENVELOPE_VERSION || env.scheme != SCHEME {
                return Err(CoreError::malformed("keyring", "invalid DPAPI envelope"));
            }
            if env.scope != self.scope_label {
                return Err(CoreError::Decrypt("keyring (wrong DPAPI scope)"));
            }
            let key = self
                .dpapi_unprotect(&env.wrapped_key_b64)
                .map_err(core_err)?;
            let mut t = Transcript::new("dern/v3/protector/dpapi");
            t.append_u64("version", u64::from(PROTECTOR_ENVELOPE_VERSION))
                .append_str("scheme", SCHEME)
                .append_str("scope", &self.scope_label)
                .append_str("wrapped", &env.wrapped_key_b64);
            let plain = key.open(
                "keyring (Windows DPAPI)",
                &env.nonce,
                t.as_bytes(),
                env.ct.as_slice(),
            )?;
            if let Ok(mut guard) = self.cached_state.lock() {
                *guard = Some((key, env.wrapped_key_b64));
            }
            Ok(plain)
        }
    }
}

/// Pluggable FIDO2 `hmac-secret` hardware unlock protector (zero `libfido2` C
/// linking) with CLI (`fido2-assert`) and in-memory test drivers.
pub mod fido2 {
    use base64::Engine as _;
    use hmac::{Hmac, Mac};

    use super::{
        AgentError, Arc, BASE64_STD, Bytes, CommandRunner, CoreError, CoreResult, Deserialize,
        Hkdf, KeyProtector, Mutex, PROTECTOR_ENVELOPE_VERSION, Result, Serialize, Sha256,
        SymmetricKey, SystemCommandRunner, Transcript, Zeroize, ZeroizeOnDrop, Zeroizing, core_err,
        random, sanitize_identifier, sha256,
    };

    /// Keyring scheme identifier for [`Fido2HmacSecretProtector`].
    pub const SCHEME: &str = "fido2-hmac-secret-xchacha20poly1305";

    /// Hardware or simulated FIDO2 `hmac-secret` challenge-response driver.
    pub trait Fido2Driver: Send + Sync {
        /// Evaluates the authenticator's CTAP2 `hmac-secret` extension over
        /// `salt` for `(rp_id, credential_id)`.
        ///
        /// With `user_verification` the assertion must verify the user (with
        /// `pin`, or however the driver asks for it). The authenticator
        /// returns a different secret with and without user verification, so
        /// a key wrapped one way only unwraps the same way.
        fn assert_hmac_secret(
            &self,
            rp_id: &str,
            credential_id: &[u8],
            salt: &[u8; 32],
            pin: Option<&str>,
            user_verification: bool,
        ) -> Result<Zeroizing<[u8; 32]>>;
    }

    /// FIDO2 `hmac-secret` driver backed by the `fido2-assert` CLI (from
    /// `libfido2-tools`) without any C library linkage in Dern.
    ///
    /// `fido2-assert` reads a PIN only from the terminal, so this driver
    /// cannot pass the configured PIN itself. When user verification is
    /// asked for it passes `-v`: the authenticator then checks the PIN that
    /// `fido2-assert` prompts for, and the assertion fails without it,
    /// instead of the PIN being silently dropped.
    pub struct Fido2TokenCliDriver {
        device_path: Option<String>,
        runner: Arc<dyn CommandRunner>,
    }

    impl Fido2TokenCliDriver {
        /// Creates a CLI driver targeting `device_path` (or auto-discovered
        /// HID token if `None`).
        #[must_use]
        pub fn new(device_path: Option<String>) -> Self {
            Self::with_runner(device_path, Arc::new(SystemCommandRunner))
        }

        /// Creates a CLI driver using a custom [`CommandRunner`] (for tests).
        #[must_use]
        pub fn with_runner(device_path: Option<String>, runner: Arc<dyn CommandRunner>) -> Self {
            Self {
                device_path,
                runner,
            }
        }
    }

    impl Fido2Driver for Fido2TokenCliDriver {
        fn assert_hmac_secret(
            &self,
            rp_id: &str,
            credential_id: &[u8],
            salt: &[u8; 32],
            _pin: Option<&str>,
            user_verification: bool,
        ) -> Result<Zeroizing<[u8; 32]>> {
            // `fido2-assert -G -h` accepts line-oriented inputs:
            // 1. clientDataHash (base64, 32 bytes)
            // 2. rp_id
            // 3. credential_id (base64)
            // 4. hmac-secret salt (base64, 32 bytes)
            let client_data_hash = sha256(salt);
            let input = Zeroizing::new(format!(
                "{}\n{}\n{}\n{}\n",
                BASE64_STD.encode(client_data_hash),
                rp_id,
                BASE64_STD.encode(credential_id),
                BASE64_STD.encode(salt),
            ));
            let mut args = vec!["-G", "-h"];
            if user_verification {
                // Never fall back to a touch-only assertion when user
                // verification was asked for.
                args.push("-v");
            }
            let dev_owned;
            if let Some(dev) = &self.device_path {
                dev_owned = dev.clone();
                args.push(&dev_owned);
            }
            let out = self
                .runner
                .run("fido2-assert", &args, Some(input.as_bytes()))?;
            if out.status_code != 0 {
                return Err(AgentError::Unauthorized(format!(
                    "fido2-assert failed ({}): {}",
                    out.status_code, out.stderr
                )));
            }
            let text = Zeroizing::new(
                String::from_utf8(out.stdout.to_vec())
                    .map_err(|_| AgentError::Protector("non-UTF8 fido2-assert output".into()))?,
            );
            // `fido2-assert -G -h` emits the 32-byte base64 hmac-secret on the
            // last non-empty line (line 5 after clientDataHash/rp_id/authData/sig).
            let secret_line = text
                .lines()
                .rev()
                .map(str::trim)
                .find(|l| !l.is_empty())
                .ok_or_else(|| AgentError::Protector("empty fido2-assert output".into()))?;
            let decoded =
                Zeroizing::new(BASE64_STD.decode(secret_line.as_bytes()).map_err(|e| {
                    AgentError::Protector(format!("invalid fido2-assert base64: {e}"))
                })?);
            if decoded.len() != 32 {
                return Err(AgentError::Protector(format!(
                    "expected 32-byte hmac-secret, got {} bytes",
                    decoded.len()
                )));
            }
            let mut secret = Zeroizing::new([0u8; 32]);
            secret.copy_from_slice(&decoded);
            Ok(secret)
        }
    }

    /// Deterministic in-memory FIDO2 `hmac-secret` driver for unit &
    /// integration tests.
    #[derive(Clone, Zeroize, ZeroizeOnDrop)]
    pub struct InMemoryFido2Driver {
        device_secret: [u8; 32],
        required_pin: Option<String>,
    }

    impl InMemoryFido2Driver {
        /// Creates a simulated FIDO2 authenticator with `device_secret` and
        /// optional PIN requirement.
        #[must_use]
        pub fn new(device_secret: [u8; 32], required_pin: Option<String>) -> Self {
            Self {
                device_secret,
                required_pin,
            }
        }
    }

    impl Fido2Driver for InMemoryFido2Driver {
        /// Like a real authenticator, checks the PIN only with user
        /// verification, and returns a different secret with and without it.
        fn assert_hmac_secret(
            &self,
            rp_id: &str,
            credential_id: &[u8],
            salt: &[u8; 32],
            pin: Option<&str>,
            user_verification: bool,
        ) -> Result<Zeroizing<[u8; 32]>> {
            if user_verification
                && let Some(expected) = &self.required_pin
                && pin != Some(expected.as_str())
            {
                return Err(AgentError::Unauthorized("invalid FIDO2 PIN".into()));
            }
            let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(&self.device_secret)
                .expect("32-byte key valid for HMAC-SHA256");
            let mut t = Transcript::new("dern/test/fido2-hmac-secret");
            t.append_str("rp_id", rp_id)
                .append("credential_id", credential_id)
                .append("salt", salt);
            if user_verification {
                t.append_str("user_verification", "required");
            }
            mac.update(t.as_bytes());
            let mut out = Zeroizing::new([0u8; 32]);
            out.copy_from_slice(&mac.finalize().into_bytes());
            Ok(out)
        }
    }

    #[derive(Clone, Serialize, Deserialize)]
    struct Fido2WrappedKey {
        rp_id: String,
        credential_id: Bytes,
        salt: Bytes,
        wrap_nonce: Bytes,
        wrap_ct: Bytes,
        /// Whether the hmac-secret that wraps the key came from an assertion
        /// with user verification. Envelopes from before this field were
        /// wrapped without it.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        user_verified: bool,
    }

    #[derive(Serialize, Deserialize)]
    struct Fido2Envelope {
        version: u32,
        scheme: String,
        wrapped_key: Fido2WrappedKey,
        nonce: Bytes,
        ct: Bytes,
    }

    #[derive(Clone)]
    struct CachedFido2Key {
        seal_key: SymmetricKey,
        wrapped: Fido2WrappedKey,
    }

    impl Drop for CachedFido2Key {
        fn drop(&mut self) {
            self.seal_key.zeroize();
        }
    }

    /// Protects a random 32-byte keyring seal key using a FIDO2 `hmac-secret`
    /// authenticator.
    pub struct Fido2HmacSecretProtector {
        rp_id: String,
        credential_id: Vec<u8>,
        pin: Mutex<Option<Zeroizing<String>>>,
        driver: Arc<dyn Fido2Driver>,
        cached: Mutex<Option<CachedFido2Key>>,
    }

    impl Fido2HmacSecretProtector {
        /// Creates a FIDO2 `hmac-secret` protector for `(rp_id, credential_id)`.
        pub fn new(
            rp_id: impl Into<String>,
            credential_id: Vec<u8>,
            pin: Option<String>,
            driver: Arc<dyn Fido2Driver>,
        ) -> Result<Self> {
            let rp_id = sanitize_identifier(&rp_id.into(), "FIDO2 RP ID")?;
            if credential_id.is_empty() || credential_id.len() > 1024 {
                return Err(AgentError::InvalidRequest(
                    "FIDO2 credential_id length must be 1..=1024 bytes".into(),
                ));
            }
            Ok(Self {
                rp_id,
                credential_id,
                pin: Mutex::new(pin.map(Zeroizing::new)),
                driver,
                cached: Mutex::new(None),
            })
        }

        /// Clears cached seal key and PIN from memory.
        pub fn clear_cached_key(&self) {
            if let Ok(mut guard) = self.cached.lock() {
                *guard = None;
            }
            if let Ok(mut guard) = self.pin.lock() {
                *guard = None;
            }
        }

        fn derive_kek(
            hmac_secret: &[u8; 32],
            salt: &[u8; 32],
            rp_id: &str,
            credential_id: &[u8],
        ) -> SymmetricKey {
            let hk = Hkdf::<Sha256>::new(Some(salt), hmac_secret);
            let mut info = Transcript::new("dern/v3/fido2-hmac-kek");
            info.append_str("rp_id", rp_id)
                .append("credential_id", credential_id);
            let mut kek = Zeroizing::new([0u8; 32]);
            hk.expand(info.as_bytes(), kek.as_mut())
                .expect("32 bytes valid for HKDF");
            SymmetricKey::from_bytes(*kek)
        }

        fn wrap_aad(
            rp_id: &str,
            credential_id: &[u8],
            salt: &[u8],
            user_verified: bool,
        ) -> Transcript {
            let mut t = Transcript::new("dern/v3/fido2-wrap");
            t.append_str("scheme", SCHEME)
                .append_str("rp_id", rp_id)
                .append("credential_id", credential_id)
                .append("salt", salt);
            if user_verified {
                t.append_str("user_verification", "required");
            }
            t
        }

        fn data_aad(wrapped: &Fido2WrappedKey) -> Transcript {
            let mut t = Transcript::new("dern/v3/fido2-data");
            t.append_u64("version", u64::from(PROTECTOR_ENVELOPE_VERSION))
                .append_str("scheme", SCHEME)
                .append_str("rp_id", &wrapped.rp_id)
                .append("credential_id", wrapped.credential_id.as_slice())
                .append("salt", wrapped.salt.as_slice())
                .append("wrap_ct", wrapped.wrap_ct.as_slice());
            t
        }

        fn pin_clone(&self) -> Option<Zeroizing<String>> {
            self.pin.lock().ok().and_then(|g| g.clone())
        }

        fn ensure_wrapped(&self) -> Result<CachedFido2Key> {
            if let Ok(guard) = self.cached.lock()
                && let Some(cached) = guard.as_ref()
            {
                return Ok(cached.clone());
            }
            let salt: [u8; 32] = random();
            let pin = self.pin_clone();
            // A configured PIN means the caller wants user verification.
            let user_verified = pin.is_some();
            let hmac_secret = self.driver.assert_hmac_secret(
                &self.rp_id,
                &self.credential_id,
                &salt,
                pin.as_deref().map(String::as_str),
                user_verified,
            )?;
            let kek = Self::derive_kek(&hmac_secret, &salt, &self.rp_id, &self.credential_id);
            let seal_key = SymmetricKey::generate();
            let aad = Self::wrap_aad(&self.rp_id, &self.credential_id, &salt, user_verified);
            let (wrap_nonce, wrap_ct) = kek.seal(aad.as_bytes(), seal_key.expose());
            let wrapped = Fido2WrappedKey {
                rp_id: self.rp_id.clone(),
                credential_id: Bytes(self.credential_id.clone()),
                salt: Bytes::from(salt),
                wrap_nonce,
                wrap_ct,
                user_verified,
            };
            let cached = CachedFido2Key { seal_key, wrapped };
            if let Ok(mut guard) = self.cached.lock() {
                *guard = Some(cached.clone());
            }
            Ok(cached)
        }
    }

    impl Drop for Fido2HmacSecretProtector {
        fn drop(&mut self) {
            self.clear_cached_key();
        }
    }

    impl KeyProtector for Fido2HmacSecretProtector {
        fn scheme(&self) -> &'static str {
            SCHEME
        }

        fn seal(&self, plaintext: &[u8]) -> CoreResult<Vec<u8>> {
            let cached = self.ensure_wrapped().map_err(core_err)?;
            let aad = Self::data_aad(&cached.wrapped);
            let (nonce, ct) = cached.seal_key.seal(aad.as_bytes(), plaintext);
            let env = Fido2Envelope {
                version: PROTECTOR_ENVELOPE_VERSION,
                scheme: SCHEME.to_owned(),
                wrapped_key: cached.wrapped.clone(),
                nonce,
                ct,
            };
            Ok(serde_json::to_vec(&env).expect("FIDO2 envelope serializes"))
        }

        fn open(&self, sealed: &[u8]) -> CoreResult<Zeroizing<Vec<u8>>> {
            let env: Fido2Envelope =
                serde_json::from_slice(sealed).map_err(|e| CoreError::malformed("keyring", e))?;
            if env.version != PROTECTOR_ENVELOPE_VERSION || env.scheme != SCHEME {
                return Err(CoreError::malformed("keyring", "invalid FIDO2 envelope"));
            }
            if env.wrapped_key.rp_id != self.rp_id
                || env.wrapped_key.credential_id.as_slice() != self.credential_id.as_slice()
            {
                return Err(CoreError::Decrypt(
                    "keyring (FIDO2 credential or RP mismatch)",
                ));
            }
            let salt: [u8; 32] = env.wrapped_key.salt.to_array("FIDO2 salt")?;
            let pin = self.pin_clone();
            // Assert the way the key was wrapped: the authenticator's secret
            // differs with and without user verification. Clearing the flag
            // only yields the other secret, which does not unwrap the key.
            let user_verified = env.wrapped_key.user_verified;
            let hmac_secret = self
                .driver
                .assert_hmac_secret(
                    &self.rp_id,
                    &self.credential_id,
                    &salt,
                    pin.as_deref().map(String::as_str),
                    user_verified,
                )
                .map_err(core_err)?;
            let kek = Self::derive_kek(&hmac_secret, &salt, &self.rp_id, &self.credential_id);
            let wrap_aad = Self::wrap_aad(&self.rp_id, &self.credential_id, &salt, user_verified);
            let raw_seal = kek.open(
                "keyring (FIDO2 unwrap)",
                &env.wrapped_key.wrap_nonce,
                wrap_aad.as_bytes(),
                env.wrapped_key.wrap_ct.as_slice(),
            )?;
            if raw_seal.len() != 32 {
                return Err(CoreError::malformed(
                    "keyring",
                    "invalid wrapped FIDO2 seal key",
                ));
            }
            let mut seal_arr = Zeroizing::new([0u8; 32]);
            seal_arr.copy_from_slice(&raw_seal);
            let seal_key = SymmetricKey::from_bytes(*seal_arr);
            let data_aad = Self::data_aad(&env.wrapped_key);
            let plaintext = seal_key.open(
                "keyring (FIDO2)",
                &env.nonce,
                data_aad.as_bytes(),
                env.ct.as_slice(),
            )?;
            // A key wrapped without user verification while a PIN is now
            // configured is not reused: the next seal wraps a fresh key with
            // user verification.
            if user_verified || pin.is_none() {
                if let Ok(mut guard) = self.cached.lock() {
                    *guard = Some(CachedFido2Key {
                        seal_key,
                        wrapped: env.wrapped_key,
                    });
                }
            } else if let Ok(mut guard) = self.cached.lock() {
                *guard = None;
            }
            Ok(plaintext)
        }
    }
}

pub use fido2::{Fido2Driver, Fido2HmacSecretProtector, Fido2TokenCliDriver, InMemoryFido2Driver};
pub use linux::{LinuxKeyringBackend, LinuxSecretServiceProtector};
pub use macos::{BoundKeychain, KeychainStore, MacOsKeychainProtector, SystemKeychain};
pub use windows::WindowsDpapiProtector;

/// Runtime selector across all supported `KeyProtector` implementations.
pub enum AnyAgentProtector {
    /// OWASP Argon2id passphrase protector.
    Passphrase(PassphraseProtector),
    /// External 32-byte key protector (e.g. Android Keystore / mobile).
    DeviceKey(DeviceKeyProtector),
    /// macOS Keychain protector.
    MacOsKeychain(MacOsKeychainProtector),
    /// Linux Secret Service / keyctl protector.
    LinuxSecretService(LinuxSecretServiceProtector),
    /// Windows DPAPI protector.
    WindowsDpapi(WindowsDpapiProtector),
    /// FIDO2 `hmac-secret` hardware protector.
    Fido2HmacSecret(Fido2HmacSecretProtector),
    /// Custom `KeyProtector` trait object.
    Custom(Arc<dyn KeyProtector>),
}

impl AnyAgentProtector {
    /// Clears any cached wrapping key held inside OS or hardware protectors.
    pub fn clear_cached_keys(&self) {
        match self {
            Self::MacOsKeychain(p) => p.clear_cached_key(),
            Self::LinuxSecretService(p) => p.clear_cached_key(),
            Self::WindowsDpapi(p) => p.clear_cached_key(),
            Self::Fido2HmacSecret(p) => p.clear_cached_key(),
            Self::Passphrase(_) | Self::DeviceKey(_) | Self::Custom(_) => {}
        }
    }
}

impl KeyProtector for AnyAgentProtector {
    fn scheme(&self) -> &'static str {
        match self {
            Self::Passphrase(p) => p.scheme(),
            Self::DeviceKey(p) => p.scheme(),
            Self::MacOsKeychain(p) => p.scheme(),
            Self::LinuxSecretService(p) => p.scheme(),
            Self::WindowsDpapi(p) => p.scheme(),
            Self::Fido2HmacSecret(p) => p.scheme(),
            Self::Custom(p) => p.scheme(),
        }
    }

    fn seal(&self, plaintext: &[u8]) -> CoreResult<Vec<u8>> {
        match self {
            Self::Passphrase(p) => p.seal(plaintext),
            Self::DeviceKey(p) => p.seal(plaintext),
            Self::MacOsKeychain(p) => p.seal(plaintext),
            Self::LinuxSecretService(p) => p.seal(plaintext),
            Self::WindowsDpapi(p) => p.seal(plaintext),
            Self::Fido2HmacSecret(p) => p.seal(plaintext),
            Self::Custom(p) => p.seal(plaintext),
        }
    }

    fn open(&self, sealed: &[u8]) -> CoreResult<Zeroizing<Vec<u8>>> {
        match self {
            Self::Passphrase(p) => p.open(sealed),
            Self::DeviceKey(p) => p.open(sealed),
            Self::MacOsKeychain(p) => p.open(sealed),
            Self::LinuxSecretService(p) => p.open(sealed),
            Self::WindowsDpapi(p) => p.open(sealed),
            Self::Fido2HmacSecret(p) => p.open(sealed),
            Self::Custom(p) => p.open(sealed),
        }
    }

    fn open_version(&self, version: u32, sealed: &[u8]) -> CoreResult<Zeroizing<Vec<u8>>> {
        match self {
            Self::Passphrase(p) => p.open_version(version, sealed),
            Self::DeviceKey(p) => p.open_version(version, sealed),
            Self::MacOsKeychain(p) => p.open_version(version, sealed),
            Self::LinuxSecretService(p) => p.open_version(version, sealed),
            Self::WindowsDpapi(p) => p.open_version(version, sealed),
            Self::Fido2HmacSecret(p) => p.open_version(version, sealed),
            Self::Custom(p) => p.open_version(version, sealed),
        }
    }
}

struct DynProtectorRef<'a>(&'a dyn KeyProtector);

impl KeyProtector for DynProtectorRef<'_> {
    fn scheme(&self) -> &'static str {
        self.0.scheme()
    }

    fn seal(&self, plaintext: &[u8]) -> CoreResult<Vec<u8>> {
        self.0.seal(plaintext)
    }

    fn open(&self, sealed: &[u8]) -> CoreResult<Zeroizing<Vec<u8>>> {
        self.0.open(sealed)
    }

    fn open_version(&self, version: u32, sealed: &[u8]) -> CoreResult<Zeroizing<Vec<u8>>> {
        self.0.open_version(version, sealed)
    }
}

/// Multi-account keyring store backed by [`dern_store::Keyring`] and any
/// [`KeyProtector`].
#[derive(Debug, Clone)]
pub struct AgentKeyringStore {
    keyring_path: PathBuf,
}

impl AgentKeyringStore {
    /// Creates an [`AgentKeyringStore`] for `keyring_path`.
    #[must_use]
    pub fn new(keyring_path: impl Into<PathBuf>) -> Self {
        Self {
            keyring_path: keyring_path.into(),
        }
    }

    /// Returns the underlying keyring file path.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.keyring_path
    }

    /// Returns the sealing scheme stored in the keyring file, or `None` if no
    /// keyring exists yet.
    pub fn sealed_scheme(&self) -> Result<Option<String>> {
        Ok(sealed_scheme(&self.keyring_path)?)
    }

    /// Loads and decrypts [`KeyringContents`] using `protector`.
    pub fn load(&self, protector: &dyn KeyProtector) -> Result<KeyringContents> {
        let ring = Keyring::new(&self.keyring_path, DynProtectorRef(protector));
        Ok(ring.load()?)
    }

    /// Seals and atomically persists `contents` using `protector`.
    pub fn save(&self, protector: &dyn KeyProtector, contents: &KeyringContents) -> Result<()> {
        let ring = Keyring::new(&self.keyring_path, DynProtectorRef(protector));
        Ok(ring.save(contents)?)
    }

    /// Atomically loads, updates via `f`, and saves the keyring under an
    /// exclusive cross-process advisory lock.
    pub fn update<T>(
        &self,
        protector: &dyn KeyProtector,
        f: impl FnOnce(&mut KeyringContents) -> CoreResult<T>,
    ) -> Result<T> {
        let ring = Keyring::new(&self.keyring_path, DynProtectorRef(protector));
        Ok(ring.update(f)?)
    }

    /// Atomically re-seals the keyring from `current` to `next` protector.
    pub fn rekey<T>(
        &self,
        current: &dyn KeyProtector,
        next: &dyn KeyProtector,
        f: impl FnOnce(&mut KeyringContents) -> CoreResult<T>,
    ) -> Result<T> {
        let ring = Keyring::new(&self.keyring_path, DynProtectorRef(current));
        Ok(ring.rekey(&DynProtectorRef(next), f)?)
    }

    /// Extracts non-secret profile summaries from `contents`.
    #[must_use]
    pub fn list_profiles(contents: &KeyringContents) -> Vec<ProfileInfo> {
        let active_did = contents.active_did.as_deref();
        contents
            .profiles()
            .values()
            .map(|p| {
                let state = match &p.state {
                    dern_core::device::DeviceState::Fresh => "fresh",
                    dern_core::device::DeviceState::Pairing => "pairing",
                    dern_core::device::DeviceState::Active { .. } => "active",
                    dern_core::device::DeviceState::Revoked { .. } => "revoked",
                };
                ProfileInfo {
                    did: p.did.clone(),
                    label: p.label.clone(),
                    active: active_did == Some(p.did.as_str()),
                    state: state.to_owned(),
                    device_id: p.identity.as_ref().map(|i| i.device.id().0),
                    has_session: p.session.is_some(),
                }
            })
            .collect()
    }

    /// Atomically switches the active profile to `did` and returns the updated
    /// [`KeyringContents`].
    pub fn switch_profile(
        &self,
        protector: &dyn KeyProtector,
        did: &str,
    ) -> Result<KeyringContents> {
        self.update(protector, |contents| {
            contents.switch_profile(did)?;
            Ok(contents.clone())
        })
    }

    /// Atomically inserts or updates `profile` in the keyring and returns the
    /// updated [`KeyringContents`].
    pub fn upsert_profile(
        &self,
        protector: &dyn KeyProtector,
        profile: AccountProfile,
    ) -> Result<KeyringContents> {
        self.update(protector, |contents| {
            contents.add_profile(profile)?;
            Ok(contents.clone())
        })
    }

    /// Atomically removes the profile for `did` from the keyring.
    pub fn remove_profile(
        &self,
        protector: &dyn KeyProtector,
        did: &str,
    ) -> Result<Option<AccountProfile>> {
        self.update(protector, |contents| Ok(contents.remove_profile(did)))
    }
}

#[cfg(test)]
mod auth_error_tests {
    use super::fido2::{Fido2Driver as _, Fido2TokenCliDriver};
    use super::linux::{LinuxKeyringBackend, LinuxSecretServiceProtector};
    use super::windows::WindowsDpapiProtector;
    use super::{AgentError, CommandOutput, CommandRunner, CoreError, KeyProtector as _, core_err};
    use std::sync::Arc;

    struct StubRunner(std::result::Result<CommandOutput, &'static str>);

    impl CommandRunner for StubRunner {
        fn run(
            &self,
            _program: &str,
            _args: &[&str],
            _stdin: Option<&[u8]>,
        ) -> super::Result<CommandOutput> {
            match &self.0 {
                Ok(out) => Ok(CommandOutput {
                    status_code: out.status_code,
                    stdout: out.stdout.clone(),
                    stderr: out.stderr.clone(),
                }),
                Err(msg) => Err(AgentError::Protector((*msg).to_owned())),
            }
        }
    }

    #[test]
    fn core_err_preserves_unauthorized_and_not_found_and_keeps_io_as_port() {
        assert!(matches!(
            core_err(AgentError::Unauthorized("bad pin".into())),
            CoreError::NotAuthorized(_)
        ));
        assert!(matches!(
            core_err(AgentError::NotFound("missing".into())),
            CoreError::NotFound(_)
        ));
        assert!(matches!(
            core_err(AgentError::Protector("spawn failed".into())),
            CoreError::Port {
                port: "protector",
                ..
            }
        ));
    }

    #[test]
    fn fido2_dpapi_and_secret_service_distinguish_auth_failures_from_io_errors() {
        let fido_auth = Fido2TokenCliDriver::with_runner(
            None,
            Arc::new(StubRunner(Ok(CommandOutput {
                status_code: 1,
                stdout: vec![].into(),
                stderr: "FIDO_ERR_PIN_INVALID".into(),
            }))),
        );
        assert!(matches!(
            fido_auth.assert_hmac_secret("example.com", b"cred", &[1u8; 32], None, true),
            Err(AgentError::Unauthorized(_))
        ));

        let fido_io =
            Fido2TokenCliDriver::with_runner(None, Arc::new(StubRunner(Err("binary not found"))));
        assert!(matches!(
            fido_io.assert_hmac_secret("example.com", b"cred", &[1u8; 32], None, true),
            Err(AgentError::Protector(_))
        ));

        let dpapi_auth = WindowsDpapiProtector::with_runner(
            "svc",
            None,
            Arc::new(StubRunner(Ok(CommandOutput {
                status_code: 1,
                stdout: vec![].into(),
                stderr: "CryptographicException".into(),
            }))),
        )
        .unwrap();
        let dpapi_sealed = serde_json::json!({
            "version": 1,
            "scheme": "windows-dpapi-xchacha20poly1305",
            "scope": "svc",
            "wrapped_key_b64": "AAAA",
            "nonce": super::Bytes::from([0u8; 24]),
            "ct": super::Bytes::from([0u8; 16]),
        })
        .to_string();
        assert!(matches!(
            dpapi_auth.open(dpapi_sealed.as_bytes()),
            Err(CoreError::NotAuthorized(_))
        ));

        let linux_denied = LinuxSecretServiceProtector::with_runner(
            "svc",
            "acct",
            LinuxKeyringBackend::SecretTool,
            Arc::new(StubRunner(Ok(CommandOutput {
                status_code: 1,
                stdout: vec![].into(),
                stderr: "Prompt dismissed: access denied".into(),
            }))),
        )
        .unwrap();
        assert!(matches!(
            linux_denied.open(b"{}"),
            Err(CoreError::NotAuthorized(_))
        ));
    }
}
