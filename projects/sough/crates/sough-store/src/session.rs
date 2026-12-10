//! Atomic `0600` storage for the user's `ATProto` OAuth grant and handle metadata.

use std::io::Write as _;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sough_atproto::OAuthGrant;
use sough_core::{Error, Result};
use tempfile::NamedTempFile;
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

/// Persisted `ATProto` OAuth grant paired with the user's display handle.
#[derive(Clone, Serialize, Deserialize, Zeroize, ZeroizeOnDrop)]
pub struct PersistedSession {
    /// Account handle or identifier displayed in the UI.
    pub handle: String,
    /// Active OAuth grant holding DPoP key and refresh token.
    pub grant: OAuthGrant,
}

/// File-backed OAuth session store (`<data_dir>/oauth_session.json`).
#[derive(Clone, Debug)]
pub struct SessionStore {
    path: PathBuf,
}

impl SessionStore {
    /// Creates a store targeting `<data_dir>/oauth_session.json`.
    #[must_use]
    pub fn in_dir(data_dir: &Path) -> Self {
        Self {
            path: data_dir.join("oauth_session.json"),
        }
    }

    /// Loads the stored OAuth session if present.
    pub fn load(&self) -> Result<Option<PersistedSession>> {
        match std::fs::read(&self.path) {
            Ok(bytes) => {
                let bytes = Zeroizing::new(bytes);
                let parsed: PersistedSession = serde_json::from_slice(&bytes)
                    .map_err(|e| Error::malformed("oauth session", e))?;
                Ok(Some(parsed))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(Error::port("session store", e)),
        }
    }

    /// Atomically persists `session` with `0600` permissions.
    pub fn save(&self, session: &PersistedSession) -> Result<()> {
        if let Some(parent) = self.path.parent() {
            ensure_private_dir(parent)?;
        }
        let dir = self.path.parent().unwrap_or_else(|| Path::new("."));
        let bytes = Zeroizing::new(
            serde_json::to_vec_pretty(session).map_err(|e| Error::malformed("oauth session", e))?,
        );
        let mut tmp = NamedTempFile::new_in(dir).map_err(|e| Error::port("session store", e))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(tmp.path(), std::fs::Permissions::from_mode(0o600))
                .map_err(|e| Error::port("session store", e))?;
        }
        tmp.write_all(&bytes)
            .map_err(|e| Error::port("session store", e))?;
        tmp.as_file()
            .sync_all()
            .map_err(|e| Error::port("session store", e))?;
        tmp.persist(&self.path)
            .map_err(|e| Error::port("session store", e.error))?;
        Ok(())
    }

    /// Removes any stored session file.
    pub fn clear(&self) -> Result<()> {
        match std::fs::remove_file(&self.path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(Error::port("session store", e)),
        }
    }
}

pub(crate) fn ensure_private_dir(dir: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt as _, PermissionsExt as _};
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true).mode(0o700);
        builder
            .create(dir)
            .map_err(|e| Error::port("store dir", e))?;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
            .map_err(|e| Error::port("store dir", e))?;
    }
    #[cfg(not(unix))]
    {
        std::fs::create_dir_all(dir).map_err(|e| Error::port("store dir", e))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_loads_and_clears_session() {
        let dir = tempfile::tempdir().unwrap();
        let store = SessionStore::in_dir(dir.path());
        assert!(store.load().unwrap().is_none());

        let sess = PersistedSession {
            handle: "alice.test".into(),
            grant: OAuthGrant {
                did: "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa".into(),
                pds: "https://pds.example".into(),
                issuer: "https://pds.example".into(),
                token_endpoint: "https://pds.example/oauth/token".into(),
                revocation_endpoint: None,
                client_id: "http://localhost?redirect_uri=x&scope=atproto".into(),
                dpop_key: "secret-scalar".into(),
                refresh_token: "rt-1".into(),
                access_token: Some("at-1".into()),
                expires_at: Some(9_999_999),
            },
        };
        store.save(&sess).unwrap();
        let loaded = store.load().unwrap().unwrap();
        assert_eq!(loaded.handle, "alice.test");
        assert_eq!(loaded.grant.refresh_token, "rt-1");
        store.clear().unwrap();
        assert!(store.load().unwrap().is_none());
    }
}
