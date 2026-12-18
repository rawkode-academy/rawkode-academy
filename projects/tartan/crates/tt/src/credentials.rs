//! Secrets on the person's machine (design D16, *Credentials*): forge credentials, keyed by the
//! forge's origin, and signing sessions, keyed by DID.
//!
//! By default secrets are stored in the operating system's credential store through `keyring`
//! (service `tt`), failing closed on keyring errors rather than silently downgrading to plaintext
//! files on disk. Explicit opt-in via `TT_CREDENTIAL_STORE=file` stores them in
//! `$XDG_STATE_HOME/tt/credentials/<name>.json` (the name in base32) with mode 0600 in a 0700
//! directory, and `tt` refuses a file or directory group or others can access. Secrets never go
//! to Git configuration, `config.toml`, child processes, logs or error messages.

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context as _, Result, bail};

use crate::paths::{self, Dirs};

/// The `keyring` service name.
const SERVICE: &str = "tt";

/// Abstraction over credential storage (OS keyring, private files, or in-memory test doubles).
pub trait CredentialStore: Send + Sync {
    /// Reads the secret stored under `name`, if any.
    fn get(&self, name: &str) -> Result<Option<String>>;
    /// Stores `secret` under `name`.
    fn set(&self, name: &str, secret: &str) -> Result<Written>;
    /// Deletes the secret stored under `name`, if any.
    fn delete(&self, name: &str) -> Result<()>;
}

/// Low-level OS keyring backend, abstracted for deterministic no-downgrade testing.
pub(crate) trait KeyringBackend: Send + Sync {
    fn get(&self, name: &str) -> std::result::Result<Option<String>, String>;
    fn set(&self, name: &str, secret: &str) -> std::result::Result<(), String>;
    fn delete(&self, name: &str) -> std::result::Result<(), String>;
}

struct OsKeyring;

impl KeyringBackend for OsKeyring {
    fn get(&self, name: &str) -> std::result::Result<Option<String>, String> {
        let entry = keyring_entry(name)?;
        match blocking(|| entry.get_password()) {
            Ok(secret) => Ok(Some(secret)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(error) => Err(error.to_string()),
        }
    }

    fn set(&self, name: &str, secret: &str) -> std::result::Result<(), String> {
        let entry = keyring_entry(name)?;
        blocking(|| entry.set_password(secret)).map_err(|error| error.to_string())
    }

    fn delete(&self, name: &str) -> std::result::Result<(), String> {
        let entry = keyring_entry(name)?;
        match blocking(|| entry.delete_credential()) {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(error) => Err(error.to_string()),
        }
    }
}

/// Where secrets are kept.
#[derive(Clone)]
pub enum Store {
    /// The OS credential store only; fails closed on keyring errors without downgrading to disk.
    Keyring(PathBuf, Arc<dyn KeyringBackend>),
    /// Private files in this directory (explicit `TT_CREDENTIAL_STORE=file` opt-in).
    File(PathBuf),
}

impl std::fmt::Debug for Store {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Store::Keyring(dir, _) => f.debug_tuple("Store::Keyring").field(dir).finish(),
            Store::File(dir) => f.debug_tuple("Store::File").field(dir).finish(),
        }
    }
}

/// Where a secret was written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Written {
    /// The OS credential store.
    Keyring,
    /// A file (its path).
    File(PathBuf),
}

impl Store {
    /// The store `TT_CREDENTIAL_STORE` names (`keyring` by default, or `file` on explicit opt-in).
    pub fn from_env(dirs: &Dirs) -> Self {
        let dir = dirs.credentials();
        match std::env::var("TT_CREDENTIAL_STORE").as_deref() {
            Ok("file") => Store::File(dir),
            _ => Store::Keyring(dir, Arc::new(OsKeyring)),
        }
    }

    fn dir(&self) -> &PathBuf {
        match self {
            Store::Keyring(dir, _) | Store::File(dir) => dir,
        }
    }

    fn file(&self, name: &str) -> PathBuf {
        self.dir().join(format!("{}.json", paths::file_name(name)))
    }

    /// Reads the secret `name`, if one is stored.
    pub fn get(&self, name: &str) -> Result<Option<String>> {
        match self {
            Store::File(_) => self.read_file(name),
            Store::Keyring(_, backend) => backend.get(name).map_err(|error| {
                anyhow::anyhow!(
                    "reading {name} from the operating system's credential store failed: {error} \
                     (unlock the keyring, or opt in to private file storage with \
                     TT_CREDENTIAL_STORE=file)"
                )
            }),
        }
    }

    fn read_file(&self, name: &str) -> Result<Option<String>> {
        let path = self.file(name);
        match std::fs::symlink_metadata(&path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => {
                return Err(error)
                    .with_context(|| format!("inspecting the credential file {}", path.display()));
            }
            Ok(_) => {}
        }
        paths::check_private(self.dir())?;
        paths::check_private(&path)?;
        let text = std::fs::read_to_string(&path)
            .with_context(|| format!("reading the credential file {}", path.display()))?;
        Ok(Some(text))
    }

    /// Stores the secret `name`.
    ///
    /// In keyring mode this fails closed on any keyring error: it never silently writes plaintext
    /// credentials to disk and never deletes an existing keyring entry on error.
    pub fn set(&self, name: &str, secret: &str) -> Result<Written> {
        match self {
            Store::Keyring(_, backend) => {
                if let Err(error) = backend.set(name, secret) {
                    bail!(
                        "storing {name} in the operating system's credential store failed: {error}; \
                         tt refuses to downgrade silently to plaintext files on disk (unlock the \
                         keyring, or opt in explicitly with TT_CREDENTIAL_STORE=file)"
                    );
                }
                Ok(Written::Keyring)
            }
            Store::File(_) => {
                let dir = self.dir();
                paths::private_dir(dir)?;
                paths::check_private(dir)?;
                let path = self.file(name);
                paths::write_private(&path, secret.as_bytes())?;
                Ok(Written::File(path))
            }
        }
    }

    /// Deletes the secret `name`.
    pub fn delete(&self, name: &str) -> Result<()> {
        match self {
            Store::Keyring(_, backend) => {
                backend.delete(name).map_err(|error| {
                    anyhow::anyhow!(
                        "deleting {name} from the operating system's credential store failed: {error}"
                    )
                })?;
                // Also remove any stale file from an earlier file-store run if present.
                let path = self.file(name);
                match std::fs::remove_file(&path) {
                    Ok(()) => Ok(()),
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
                    Err(error) => Err(error)
                        .with_context(|| format!("deleting the credential {}", path.display())),
                }
            }
            Store::File(_) => {
                let path = self.file(name);
                match std::fs::remove_file(&path) {
                    Ok(()) => Ok(()),
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
                    Err(error) => Err(error)
                        .with_context(|| format!("deleting the credential {}", path.display())),
                }
            }
        }
    }

    /// A one-line description of where a secret written as `written` lives.
    pub fn describe(written: &Written) -> String {
        match written {
            Written::Keyring => "in the operating system's credential store".to_owned(),
            Written::File(path) => format!(
                "in {} (mode 0600, TT_CREDENTIAL_STORE=file)",
                path.display()
            ),
        }
    }
}

impl CredentialStore for Store {
    fn get(&self, name: &str) -> Result<Option<String>> {
        Store::get(self, name)
    }

    fn set(&self, name: &str, secret: &str) -> Result<Written> {
        Store::set(self, name, secret)
    }

    fn delete(&self, name: &str) -> Result<()> {
        Store::delete(self, name)
    }
}

fn keyring_entry(name: &str) -> std::result::Result<keyring::Entry, String> {
    if let Err(error) = keyring::Entry::store_status() {
        return Err(format!("credential store unavailable: {error}"));
    }
    keyring::Entry::new(SERVICE, name).map_err(|error| error.to_string())
}

/// Runs a blocking operation (D-Bus keyring call, file lock) outside multi-threaded tokio
/// worker threads, without panicking on a `current_thread` runtime.
pub(crate) fn blocking<T>(call: impl FnOnce() -> T) -> T {
    match tokio::runtime::Handle::try_current() {
        Ok(handle) if handle.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread => {
            tokio::task::block_in_place(call)
        }
        _ => call(),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    use super::*;

    struct FakeKeyring {
        data: Mutex<HashMap<String, String>>,
        fail_get: AtomicBool,
        fail_set: AtomicBool,
        deletes: AtomicUsize,
    }

    impl FakeKeyring {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                data: Mutex::new(HashMap::new()),
                fail_get: AtomicBool::new(false),
                fail_set: AtomicBool::new(false),
                deletes: AtomicUsize::new(0),
            })
        }
    }

    impl KeyringBackend for FakeKeyring {
        fn get(&self, name: &str) -> std::result::Result<Option<String>, String> {
            if self.fail_get.load(Ordering::Relaxed) {
                return Err("keyring locked".to_owned());
            }
            Ok(self.data.lock().expect("lock").get(name).cloned())
        }

        fn set(&self, name: &str, secret: &str) -> std::result::Result<(), String> {
            if self.fail_set.load(Ordering::Relaxed) {
                return Err("D-Bus timeout".to_owned());
            }
            self.data
                .lock()
                .expect("lock")
                .insert(name.to_owned(), secret.to_owned());
            Ok(())
        }

        fn delete(&self, name: &str) -> std::result::Result<(), String> {
            self.deletes.fetch_add(1, Ordering::Relaxed);
            self.data.lock().expect("lock").remove(name);
            Ok(())
        }
    }

    #[test]
    fn keyring_transient_failure_fails_closed_without_plaintext_downgrade() {
        let temp = tempfile::tempdir().expect("temp");
        let dir = temp.path().join("credentials");
        let backend = FakeKeyring::new();
        let store = Store::Keyring(dir.clone(), backend.clone());

        // Seed an existing entry in the keyring.
        assert_eq!(
            store.set("did:plc:abc", "existing-secret").expect("set"),
            Written::Keyring
        );

        // Transient set error must fail closed: no plaintext file written, existing entry intact.
        backend.fail_set.store(true, Ordering::Relaxed);
        let err = store
            .set("did:plc:abc", "rotated-secret")
            .expect_err("must fail closed");
        assert!(
            err.to_string().contains("TT_CREDENTIAL_STORE=file"),
            "{err}"
        );
        assert!(!dir.exists(), "must not create plaintext credential dir");
        assert_eq!(
            backend.deletes.load(Ordering::Relaxed),
            0,
            "must not delete existing keyring entry on error"
        );
        assert_eq!(
            store.get("did:plc:abc").expect("get").as_deref(),
            Some("existing-secret")
        );

        // Transient get error must fail closed rather than returning Ok(None).
        backend.fail_get.store(true, Ordering::Relaxed);
        let err = store.get("did:plc:abc").expect_err("must fail closed");
        assert!(err.to_string().contains("keyring locked"), "{err}");
    }

    #[cfg(unix)]
    #[test]
    fn the_file_store_writes_0600_and_refuses_loosened_files() {
        use std::os::unix::fs::PermissionsExt as _;
        let temp = tempfile::tempdir().expect("temp");
        let store = Store::File(temp.path().join("credentials"));
        let written = store
            .set("https://forge.example", "tartan_cli_secret")
            .expect("set");
        let Written::File(path) = written else {
            panic!("the file store writes files");
        };
        let mode = std::fs::metadata(&path)
            .expect("metadata")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
        assert_eq!(
            store.get("https://forge.example").expect("get").as_deref(),
            Some("tartan_cli_secret")
        );
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).expect("chmod");
        let error = store
            .get("https://forge.example")
            .expect_err("a loosened file is refused")
            .to_string();
        assert!(
            error.contains(
                &path
                    .file_name()
                    .expect("name")
                    .to_string_lossy()
                    .to_string()
            ),
            "{error}"
        );
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).expect("chmod");
        std::fs::set_permissions(
            temp.path().join("credentials"),
            std::fs::Permissions::from_mode(0o755),
        )
        .expect("chmod");
        let error = store
            .get("https://forge.example")
            .expect_err("a loosened directory is refused")
            .to_string();
        assert!(error.contains("credentials"), "{error}");
        std::fs::set_permissions(
            temp.path().join("credentials"),
            std::fs::Permissions::from_mode(0o700),
        )
        .expect("chmod");
        store.delete("https://forge.example").expect("delete");
        assert_eq!(store.get("https://forge.example").expect("get"), None);
    }
}
