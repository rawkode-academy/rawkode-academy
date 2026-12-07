//! Loads this device's keyring, store and network session.

use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use anyhow::{Context as _, Result, bail};
use kist_atproto::{AtprotoNetwork, PlcResolver, Session, Xrpc};
use kist_core::engine::Engine;
use kist_core::ports::SystemClock;
use kist_core::vault::VaultRef;
use kist_store::{Keyring, KeyringContents, PassphraseProtector, SessionConfig, TursoTrustStore};

use crate::LoginArgs;

/// The engine type the CLI runs.
pub type KistEngine = Engine<AtprotoNetwork, TursoTrustStore, SystemClock>;

/// Process-wide CLI context.
pub struct Ctx {
    home: PathBuf,
    passphrase: OnceLock<String>,
}

impl Ctx {
    /// Uses `home`, or `~/.kist`.
    pub fn new(home: Option<PathBuf>) -> Self {
        let home = home.unwrap_or_else(|| {
            std::env::var_os("HOME").map_or_else(
                || PathBuf::from(".kist"),
                |h| PathBuf::from(h).join(".kist"),
            )
        });
        Self {
            home,
            passphrase: OnceLock::new(),
        }
    }

    fn passphrase(&self) -> Result<String> {
        if let Some(p) = self.passphrase.get() {
            return Ok(p.clone());
        }
        let p = match std::env::var("KIST_PASSPHRASE") {
            Ok(p) => p,
            Err(_) => {
                rpassword::prompt_password("Kist passphrase: ").context("reading passphrase")?
            }
        };
        if p.is_empty() {
            bail!("an empty passphrase is not allowed");
        }
        Ok(self.passphrase.get_or_init(|| p).clone())
    }

    /// The keyring file.
    pub fn keyring(&self) -> Result<Keyring<PassphraseProtector>> {
        Ok(Keyring::new(
            self.home.join("keyring.json"),
            PassphraseProtector::new(self.passphrase()?),
        ))
    }

    /// Opens the encrypted Turso store.
    pub async fn store(&self, contents: &KeyringContents) -> Result<TursoTrustStore> {
        std::fs::create_dir_all(&self.home)?;
        Ok(TursoTrustStore::open(&self.home.join("kist.db"), &contents.db_key).await?)
    }

    /// Signs in and builds the network adapter.
    pub async fn network(&self, session: &SessionConfig) -> Result<AtprotoNetwork> {
        let s = Session::login(
            Xrpc::new(),
            &session.pds,
            &session.identifier,
            &session.password,
        )
        .await
        .with_context(|| format!("signing in to {}", session.pds))?;
        Ok(AtprotoNetwork::new(
            s,
            Arc::new(PlcResolver::new(&session.plc)),
        ))
    }

    /// Loads an enrolled device's engine.
    pub async fn engine(&self) -> Result<(KistEngine, KeyringContents)> {
        let contents = self.keyring()?.load()?;
        contents.state.require_active()?;
        let identity = contents
            .identity
            .clone()
            .context("keyring has no identity")?;
        let session = contents
            .session
            .clone()
            .context("keyring has no PDS session")?;
        let net = self.network(&session).await?;
        if kist_core::ports::Publisher::did(&net) != identity.did {
            bail!("PDS session is for a different account than this device");
        }
        let store = self.store(&contents).await?;
        Ok((Engine::new(net, store, SystemClock, identity), contents))
    }
}

impl From<&LoginArgs> for SessionConfig {
    fn from(l: &LoginArgs) -> Self {
        Self {
            pds: l.pds.clone(),
            identifier: l.handle.clone(),
            password: l.password.clone(),
            plc: l.plc.clone(),
        }
    }
}

/// Resolves a vault argument: a full `at:space/...` reference, or the name of
/// a vault this device can open.
pub async fn resolve_vault(engine: &KistEngine, arg: &str) -> Result<VaultRef> {
    if arg.starts_with("at:space/") {
        return Ok(VaultRef::parse(arg)?);
    }
    let mut found = Vec::new();
    for vault in engine.list_vaults().await? {
        if let Ok(view) = engine.open_vault(&vault).await
            && view.name.eq_ignore_ascii_case(arg)
        {
            found.push(vault);
        }
    }
    match found.len() {
        0 => bail!("no vault named {arg:?}; use `kist vault list`"),
        1 => Ok(found.remove(0)),
        _ => bail!("several vaults are named {arg:?}; pass the at:space/ reference"),
    }
}

/// Resolves an account argument: a DID, or a handle.
pub async fn resolve_account(engine: &KistEngine, arg: &str) -> Result<String> {
    if arg.starts_with("did:") {
        return Ok(arg.to_owned());
    }
    Ok(kist_core::ports::Directory::resolve_handle(engine.network(), arg).await?)
}
