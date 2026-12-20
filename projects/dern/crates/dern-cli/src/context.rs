//! Loads this device's keyring, store, network session and working copy.

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use anyhow::{Context as _, Result, bail};
use dern_atproto::oauth::{self, GrantSink, Loopback, OAuthGrant, SharedGrant};
use dern_atproto::{
    AtprotoNetwork, DidResolver as _, PlcResolver, Session, Xrpc, is_loopback_http,
    resolve_dns_anchor_at, resolve_identity,
};
use dern_core::bundle::TrustAnchor;
use dern_core::engine::{Engine, UnopenedVaults};
use dern_core::env_policy::is_dern_var;
use dern_core::ports::SystemClock;
use dern_core::vault::VaultRef;
use dern_cue::{CueEvaluator, Workspace};
use dern_store::{
    Keyring, KeyringContents, OAuthSession, PassphraseProtector, SessionConfig, TursoTrustStore,
    sealed_scheme,
};
use zeroize::Zeroizing;

use crate::LoginArgs;

/// The engine type the CLI runs.
pub type DernEngine = Engine<AtprotoNetwork, TursoTrustStore, SystemClock>;

/// Process-wide CLI context.
pub struct Ctx {
    home: PathBuf,
    passphrase: OnceLock<Zeroizing<String>>,
    json: bool,
    #[cfg(test)]
    test_mode: bool,
}

impl Ctx {
    /// Uses `home`, or `~/.dern`.
    pub fn new(home: Option<PathBuf>) -> Self {
        let home = home.unwrap_or_else(|| {
            std::env::var_os("HOME").map_or_else(
                || PathBuf::from(".dern"),
                |h| PathBuf::from(h).join(".dern"),
            )
        });
        Self {
            home,
            passphrase: OnceLock::new(),
            json: false,
            #[cfg(test)]
            test_mode: false,
        }
    }

    /// Configures whether commands should emit structured JSON output.
    #[must_use]
    pub fn with_json(mut self, json: bool) -> Self {
        self.json = json;
        self
    }

    /// Whether structured JSON output was requested (`--json`).
    #[must_use]
    pub const fn is_json(&self) -> bool {
        self.json
    }

    /// Base state directory for this Dern install (`~/.dern` or `--home`).
    #[must_use]
    pub fn home(&self) -> &Path {
        &self.home
    }

    /// Path to the keyring file in this home directory.
    #[must_use]
    pub fn keyring_path(&self) -> PathBuf {
        self.home.join("keyring.json")
    }

    /// Whether a passphrase has already been cached on this context.
    #[must_use]
    pub fn has_cached_passphrase(&self) -> bool {
        self.passphrase.get().is_some()
    }

    #[cfg_attr(not(test), allow(clippy::unused_self))]
    pub(crate) const fn is_test_mode(&self) -> bool {
        #[cfg(test)]
        {
            self.test_mode
        }
        #[cfg(not(test))]
        {
            false
        }
    }

    #[cfg(test)]
    pub(crate) fn with_test_passphrase(home: PathBuf, passphrase: &str) -> Self {
        let cell = OnceLock::new();
        let _ = cell.set(Zeroizing::new(passphrase.to_owned()));
        Self {
            home,
            passphrase: cell,
            json: false,
            test_mode: true,
        }
    }

    /// Connects to a running `dern-agent` for this `home` if available (and
    /// unlocks it once via OS protector or passphrase if currently locked),
    /// returning `None` when no agent daemon is running or `DERN_NO_AGENT=1`.
    pub async fn agent_session(&self) -> Result<Option<dern_agent::AgentClient>> {
        if std::env::var_os("DERN_NO_AGENT").is_some_and(|v| !v.is_empty()) {
            return Ok(None);
        }
        let sock = dern_agent::socket_path_for_home(&self.home);
        let Ok(mut client) = dern_agent::AgentClient::connect(&sock).await else {
            return Ok(None);
        };
        let Ok(status) = client.status().await else {
            return Ok(None);
        };
        if status.unlocked {
            return Ok(Some(client));
        }
        let Some(scheme) = sealed_scheme(&self.keyring_path())? else {
            return Ok(None);
        };
        if is_passphrase_scheme(&scheme) {
            let pass = self.passphrase()?;
            client.unlock_passphrase(&*pass, None, None).await?;
            return Ok(Some(client));
        }
        match client.unlock_with_protector(None, None).await {
            Ok(_) => Ok(Some(client)),
            Err(e) if matches!(e.code(), dern_agent::AgentErrorCode::Unsupported) => {
                let pass = self.passphrase()?;
                client.unlock_passphrase(&*pass, None, None).await?;
                Ok(Some(client))
            }
            Err(e) => Err(e.into()),
        }
    }
}

pub(crate) fn is_passphrase_scheme(scheme: &str) -> bool {
    scheme == "argon2id-xchacha20poly1305" || scheme == "passphrase"
}

impl Ctx {
    /// Reads the existing passphrase from `DERN_PASSPHRASE` or prompts once.
    pub fn passphrase(&self) -> Result<Zeroizing<String>> {
        if let Some(p) = self.passphrase.get() {
            return Ok(p.clone());
        }
        let p = Zeroizing::new(match std::env::var("DERN_PASSPHRASE") {
            Ok(p) => p,
            Err(_) => {
                rpassword::prompt_password("Dern passphrase: ").context("reading passphrase")?
            }
        });
        if p.is_empty() {
            bail!("an empty passphrase is not allowed");
        }
        Ok(self.passphrase.get_or_init(|| p).clone())
    }

    /// Reads a passphrase for setup (`init`, `recover`, `device join`). When
    /// creating a new keyring interactively, prompts twice to confirm it.
    fn setup_passphrase(&self) -> Result<Zeroizing<String>> {
        if let Some(p) = self.passphrase.get() {
            return Ok(p.clone());
        }
        if let Ok(p) = std::env::var("DERN_PASSPHRASE") {
            let p = Zeroizing::new(p);
            if p.is_empty() {
                bail!("an empty passphrase is not allowed");
            }
            return Ok(self.passphrase.get_or_init(|| p).clone());
        }
        if sealed_scheme(&self.keyring_path())?.is_some() {
            return self.passphrase();
        }
        let p = Zeroizing::new(
            rpassword::prompt_password("New Dern passphrase: ").context("reading passphrase")?,
        );
        if p.is_empty() {
            bail!("an empty passphrase is not allowed");
        }
        let confirm = Zeroizing::new(
            rpassword::prompt_password("Confirm passphrase: ")
                .context("reading passphrase confirmation")?,
        );
        if *p != *confirm {
            bail!("passphrases do not match");
        }
        drop(confirm);
        Ok(self.passphrase.get_or_init(|| p).clone())
    }

    /// The keyring file, protected by the cached/prompted passphrase.
    pub fn keyring(&self) -> Result<Keyring<PassphraseProtector>> {
        self.keyring_with_passphrase(self.passphrase()?)
    }

    /// The keyring file for setup (`init`, `recover`, `device join`),
    /// confirming a newly chosen passphrase when creating the keyring.
    pub fn setup_keyring(&self) -> Result<Keyring<PassphraseProtector>> {
        self.keyring_with_passphrase(self.setup_passphrase()?)
    }

    /// Opens the keyring under an explicit passphrase.
    pub fn keyring_with_passphrase(
        &self,
        mut passphrase: Zeroizing<String>,
    ) -> Result<Keyring<PassphraseProtector>> {
        let protector = PassphraseProtector::new(std::mem::take(&mut *passphrase))?;
        Ok(Keyring::new(self.keyring_path(), protector))
    }

    /// Deletes the trust store before this device is set up: one left by an
    /// abandoned attempt is sealed under a key that was never saved.
    pub fn discard_store(&self) -> Result<()> {
        Ok(TursoTrustStore::discard(&self.home.join("dern.db"))?)
    }

    /// Opens the encrypted Turso store.
    pub async fn store(&self, contents: &KeyringContents) -> Result<TursoTrustStore> {
        std::fs::create_dir_all(&self.home)?;
        Ok(TursoTrustStore::open(&self.home.join("dern.db"), &contents.db_key).await?)
    }

    /// Resumes the stored session and builds the network adapter. A rotated
    /// OAuth refresh token is written back to the keyring atomically when used.
    pub async fn network(&self, session: &SessionConfig) -> Result<AtprotoNetwork> {
        let insecure_xrpc = allow_insecure_xrpc(Some(&session.pds));
        let insecure_plc = allow_insecure_plc(&session.plc);
        let xrpc = Xrpc::new().with_insecure_local(insecure_xrpc);
        let resolver = Arc::new(
            PlcResolver::new(&session.plc)
                .with_insecure_plc(insecure_plc)
                .with_insecure_local(insecure_xrpc),
        );
        let s = if let Some(o) = &session.oauth {
            Session::oauth_shared(
                xrpc,
                to_grant(o),
                Some(self.grant_sink()?),
                Some(self.shared_grant(&o.did)?),
            )
            .context("resuming the OAuth session; run `dern login` to sign in again")?
        } else {
            Session::login(xrpc, &session.pds, &session.identifier, &session.password)
                .await
                .with_context(|| format!("signing in to {}", sanitize_terminal(&session.pds)))?
        };
        Ok(AtprotoNetwork::new(s, resolver))
    }

    /// Serialises OAuth refreshes across `dern` processes using this home.
    ///
    /// Without it, two commands run at once could each spend the stored
    /// single-use refresh token, and the server would end the grant of the
    /// one that lost. The lock is an exclusive OS file lock on
    /// `oauth-refresh.lock`, released when the guard drops or the process
    /// exits; the loader reads the grant the keyring now holds for `did`.
    fn shared_grant(&self, did: &str) -> Result<SharedGrant> {
        let lock_path = self.home.join("oauth-refresh.lock");
        let path = self.keyring_path();
        let passphrase = self.passphrase()?;
        let did = did.to_owned();
        Ok(SharedGrant {
            lock: Arc::new(move || {
                let lock_path = lock_path.clone();
                Box::pin(async move {
                    let file = tokio::task::spawn_blocking(move || -> std::io::Result<_> {
                        let file = open_lock_file(&lock_path)?;
                        file.lock()?;
                        Ok(file)
                    })
                    .await
                    .map_err(|e| dern_core::Error::port("oauth lock", e))?
                    .map_err(|e| dern_core::Error::port("oauth lock", e))?;
                    let guard: Box<dyn Send> = Box::new(file);
                    Ok(guard)
                })
            }),
            load: Arc::new(move || {
                let path = path.clone();
                let mut passphrase = passphrase.clone();
                let did = did.clone();
                Box::pin(async move {
                    tokio::task::spawn_blocking(move || -> dern_core::Result<Option<OAuthGrant>> {
                        let protector = PassphraseProtector::new(std::mem::take(&mut *passphrase))?;
                        let contents = Keyring::new(&path, protector).load()?;
                        let stored = contents
                            .profiles
                            .get(&did)
                            .and_then(|p| p.session.as_ref())
                            .and_then(|s| s.oauth.as_ref())
                            .or_else(|| contents.session.as_ref().and_then(|s| s.oauth.as_ref()))
                            .filter(|o| o.did == did);
                        Ok(stored.map(to_grant))
                    })
                    .await
                    .map_err(|e| dern_core::Error::port("keyring", e))?
                })
            }),
        })
    }

    /// Saves rotated refresh tokens into the keyring's stored session
    /// atomically under an exclusive advisory lock, offloaded from Tokio workers.
    fn grant_sink(&self) -> Result<GrantSink> {
        let path = self.keyring_path();
        let passphrase = self.passphrase()?;
        Ok(Arc::new(move |grant: OAuthGrant| {
            let path = path.clone();
            let mut passphrase = passphrase.clone();
            Box::pin(async move {
                let join = tokio::task::spawn_blocking(move || -> dern_core::Result<()> {
                    let protector = PassphraseProtector::new(std::mem::take(&mut *passphrase))?;
                    let ring = Keyring::new(&path, protector);
                    ring.try_update(|contents| {
                        contents.sync_active_profile();
                        if let Some(stored) =
                            contents.session.as_mut().and_then(|s| s.oauth.as_mut())
                            && stored.did == grant.did
                        {
                            *stored = from_grant(&grant);
                            return Ok(Some(()));
                        }
                        if let Some(profile) = contents.profiles.get_mut(&grant.did)
                            && let Some(stored) =
                                profile.session.as_mut().and_then(|s| s.oauth.as_mut())
                            && stored.did == grant.did
                        {
                            *stored = from_grant(&grant);
                            return Ok(Some(()));
                        }
                        // Not saved yet (first sign-in) or DID mismatch.
                        Ok(None)
                    })?;
                    Ok(())
                })
                .await;
                match join {
                    Ok(res) => res,
                    Err(e) => Err(dern_core::Error::port(
                        "keyring",
                        format!("persisting rotated OAuth session failed: {e}"),
                    )),
                }
            })
        }))
    }

    /// Signs in afresh: with OAuth in a browser, or with a password on a
    /// test network.
    pub async fn sign_in(&self, login: &LoginArgs) -> Result<AtprotoNetwork> {
        let insecure_xrpc = allow_insecure_xrpc(login.pds.as_deref());
        let insecure_plc = allow_insecure_plc(&login.plc);
        let xrpc = Xrpc::new().with_insecure_local(insecure_xrpc);
        let resolver = Arc::new(
            PlcResolver::new(&login.plc)
                .with_insecure_plc(insecure_plc)
                .with_insecure_local(insecure_xrpc),
        );
        let did = resolve_identity(
            &xrpc,
            resolver.as_ref(),
            login.pds.as_deref(),
            &login.handle,
        )
        .await
        .with_context(|| format!("resolving {}", sanitize_terminal(&login.handle)))?;
        let session = if let Some(password) = &login.password {
            let pds = match &login.pds {
                Some(p) => p.clone(),
                None => resolver.pds_endpoint(&did).await?,
            };
            Session::login(xrpc, &pds, &login.handle, password)
                .await
                .with_context(|| format!("signing in to {}", sanitize_terminal(&pds)))?
        } else {
            let loopback = Loopback::bind()?;
            let hint = (!login.handle.starts_with("did:")).then_some(login.handle.as_str());
            let auth = oauth::authorize(
                &xrpc,
                resolver.as_ref(),
                &did,
                hint,
                loopback.redirect_uri(),
            )
            .await
            .context("starting OAuth sign-in")?;
            eprintln!(
                "To let Dern use {}, open this link and approve:\n\n  {}\n",
                sanitize_terminal(&did),
                auth.url()
            );
            open_browser(auth.url());
            eprintln!("Waiting for approval...");
            let query = Zeroizing::new(loopback.wait(auth.state(), Duration::from_mins(10)).await?);
            let grant = auth.complete(&xrpc, &query).await?;
            Session::oauth(xrpc, grant, None)?
        };
        if session.did() != did {
            bail!(
                "signed in as {}, not {}",
                sanitize_terminal(session.did()),
                sanitize_terminal(&did)
            );
        }
        Ok(AtprotoNetwork::new(session, resolver))
    }

    /// The session to store for `net`, with its current OAuth grant.
    pub async fn session_config(net: &AtprotoNetwork, login: &LoginArgs) -> SessionConfig {
        let s = net.session();
        let oauth = s.oauth_grant().await.as_ref().map(from_grant);
        SessionConfig {
            pds: s.pds().to_owned(),
            identifier: login.handle.clone(),
            password: if oauth.is_some() {
                String::new()
            } else {
                login.password.clone().unwrap_or_default()
            },
            plc: login.plc.clone(),
            oauth,
        }
    }

    /// Loads an enrolled device's engine.
    pub async fn engine(&self) -> Result<(DernEngine, KeyringContents)> {
        if sealed_scheme(&self.keyring_path())?.is_none() {
            bail!(
                "this device is not set up; run `dern init`, `dern recover` or `dern device join`"
            );
        }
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
        if dern_core::ports::Publisher::did(&net) != identity.did {
            bail!("PDS session is for a different account than this device");
        }
        let store = self.store(&contents).await?;
        Ok((
            wire(Engine::new(net, store, SystemClock, identity)),
            contents,
        ))
    }

    /// The working copy: `dir` if given, else the one `dern init` recorded.
    pub fn workspace(&self, dir: Option<&Path>) -> Result<Workspace> {
        if let Some(d) = dir {
            return Ok(Workspace::new(d));
        }
        let pointer = self.home.join("workspace");
        let path = std::fs::read_to_string(&pointer).with_context(|| {
            format!(
                "no working copy recorded in {}; pass --dir",
                pointer.display()
            )
        })?;
        Ok(Workspace::new(path.trim()))
    }

    /// Records `dir` as the default working copy.
    pub fn set_workspace(&self, dir: &Path) -> Result<()> {
        std::fs::create_dir_all(&self.home)?;
        let abs = std::path::absolute(dir)?;
        std::fs::write(
            self.home.join("workspace"),
            abs.to_string_lossy().as_bytes(),
        )?;
        Ok(())
    }
}

fn devnet_env_enabled() -> bool {
    std::env::var_os("DERN_DEVNET").is_some_and(|v| !v.is_empty())
}

/// Whether explicit local loopback `http://` PDS/OAuth endpoints may be used (devnet mode).
#[must_use]
pub fn allow_insecure_xrpc(pds: Option<&str>) -> bool {
    devnet_env_enabled() || pds.is_some_and(is_loopback_http)
}

/// Whether an explicit local loopback `http://` PLC directory URL may be used.
#[must_use]
pub fn allow_insecure_plc(plc: &str) -> bool {
    devnet_env_enabled() || is_loopback_http(plc)
}

/// Attaches the CUE evaluator to an engine.
pub fn wire(engine: DernEngine) -> DernEngine {
    engine.with_evaluator(Arc::new(CueEvaluator))
}

/// Creates a private file (`0600` on Unix) refusing symlinks and overwriting.
pub fn write_private_new(path: &Path, contents: &[u8]) -> std::io::Result<()> {
    use std::io::Write as _;
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        opts.mode(0o600);
    }
    let mut f = opts.open(path)?;
    f.write_all(contents)?;
    f.sync_all()
}

/// Ensures `dir` exists with `0o700` permissions on Unix.
pub fn ensure_private_dir(dir: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt as _;
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true).mode(0o700);
        builder
            .create(dir)
            .with_context(|| format!("creating {}", dir.display()))?;
    }
    #[cfg(not(unix))]
    {
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    Ok(())
}

/// Atomically writes `contents` to `path` with mode `0o600` on Unix, refusing
/// symlinks and non-regular files at the destination.
pub fn write_private_atomic(path: &Path, contents: &[u8]) -> Result<()> {
    use std::io::Write as _;

    match std::fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                bail!("refusing to write through symlink {}", path.display());
            }
            if !meta.is_file() {
                bail!("destination {} is not a regular file", path.display());
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e).with_context(|| format!("checking {}", path.display())),
    }

    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    ensure_private_dir(parent)?;

    let mut builder = tempfile::Builder::new();
    builder.prefix(".dern-tmp-").suffix(".tmp");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        builder.permissions(std::fs::Permissions::from_mode(0o600));
    }
    let mut tmp = builder
        .tempfile_in(parent)
        .with_context(|| format!("creating temporary file in {}", parent.display()))?;
    tmp.write_all(contents)?;
    tmp.as_file().sync_all()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(tmp.path(), std::fs::Permissions::from_mode(0o600))?;
    }
    tmp.persist(path)
        .map_err(|e| anyhow::Error::new(e.error).context(format!("writing {}", path.display())))?;
    #[cfg(unix)]
    {
        if let Ok(dir_file) = std::fs::File::open(parent) {
            let _ = dir_file.sync_all();
        }
    }
    Ok(())
}

/// Prints a JSON value prettily to stdout, sanitizing terminal controls on a TTY.
pub fn print_json(value: &serde_json::Value) -> Result<()> {
    use std::io::IsTerminal as _;
    let pretty = Zeroizing::new(serde_json::to_string_pretty(value)?);
    if std::io::stdout().is_terminal() {
        println!("{}", sanitize_terminal_keep_newlines(&pretty));
    } else {
        println!("{}", pretty.as_str());
    }
    Ok(())
}

/// Converts a JSON value to a displayable scalar string (or compact JSON for objects/arrays).
#[must_use]
pub fn json_value_to_string_opt(v: &serde_json::Value) -> Option<String> {
    match v {
        serde_json::Value::Null => None,
        serde_json::Value::String(s) => Some(s.clone()),
        serde_json::Value::Bool(b) => Some(b.to_string()),
        serde_json::Value::Number(n) => Some(n.to_string()),
        other => Some(other.to_string()),
    }
}

/// Revokes a stored session's OAuth grant at its authorization server (RFC
/// 7009), so a copy of the refresh token stops working once the profile that
/// held it is gone. Returns `false`, without any request, for a password
/// session, which keeps no token to revoke.
pub async fn revoke_oauth_session(session: &SessionConfig) -> Result<bool> {
    let Some(stored) = &session.oauth else {
        return Ok(false);
    };
    let insecure_xrpc = allow_insecure_xrpc(Some(&session.pds));
    let xrpc = Xrpc::new().with_insecure_local(insecure_xrpc);
    oauth::revoke(&xrpc, &to_grant(stored)).await?;
    Ok(true)
}

fn to_grant(o: &OAuthSession) -> OAuthGrant {
    OAuthGrant {
        did: o.did.clone(),
        pds: o.pds.clone(),
        issuer: o.issuer.clone(),
        token_endpoint: o.token_endpoint.clone(),
        revocation_endpoint: o.revocation_endpoint.clone(),
        client_id: o.client_id.clone(),
        dpop_key: o.dpop_key.clone(),
        refresh_token: o.refresh_token.clone(),
        access_token: o.access_token.clone(),
        expires_at: o.expires_at,
    }
}

fn from_grant(g: &OAuthGrant) -> OAuthSession {
    OAuthSession {
        did: g.did.clone(),
        pds: g.pds.clone(),
        issuer: g.issuer.clone(),
        token_endpoint: g.token_endpoint.clone(),
        revocation_endpoint: g.revocation_endpoint.clone(),
        client_id: g.client_id.clone(),
        dpop_key: g.dpop_key.clone(),
        refresh_token: g.refresh_token.clone(),
        access_token: g.access_token.clone(),
        expires_at: g.expires_at,
    }
}

/// Tries to open `url` in a browser, scrubbing `DERN_*` secrets from the child.
fn open_browser(url: &str) {
    if std::env::var_os("DERN_NO_BROWSER").is_some() {
        return;
    }
    let opener = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(windows) {
        "explorer"
    } else {
        "xdg-open"
    };
    let mut cmd = std::process::Command::new(opener);
    cmd.arg(url)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    for (k, _) in std::env::vars_os() {
        if is_dern_var(&k.to_string_lossy()) {
            cmd.env_remove(&k);
        }
    }
    let _ = cmd.spawn();
}

/// Escapes all ASCII and Unicode control characters (including ANSI ESC and C1
/// controls) in untrusted text printed to a terminal.
#[must_use]
pub fn sanitize_terminal(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if c.is_control() {
            for ec in c.escape_default() {
                out.push(ec);
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Escapes control characters except `\n` and `\t` for multiline terminal text.
#[must_use]
pub fn sanitize_terminal_keep_newlines(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if c.is_control() && c != '\n' && c != '\t' {
            for ec in c.escape_default() {
                out.push(ec);
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Formats a hex fingerprint into space-separated 4-character blocks.
#[must_use]
pub fn format_fingerprint(fp: &str) -> String {
    let mut out = String::with_capacity(fp.len() + fp.len() / 4);
    for (i, c) in fp.chars().enumerate() {
        if i > 0 && i % 4 == 0 {
            out.push(' ');
        }
        out.push(c);
    }
    out
}

/// Prints vault warnings to stderr with terminal escape sanitization.
pub fn print_warnings(warnings: &[String]) {
    for w in warnings {
        eprintln!("warning: {}", sanitize_terminal(w));
    }
}

/// Fails a search by name that a vault it could neither open nor rule out
/// stops from settling on `matches`: see [`UnopenedVaults::blocking`].
pub fn check_unopened_vaults(
    unopened: UnopenedVaults,
    me: &str,
    matches: &[&VaultRef],
) -> Result<()> {
    match unopened.blocking(me, matches) {
        None => Ok(()),
        Some((vault, error)) => Err(anyhow::Error::from(error).context(format!(
            "vault {} could not be opened, so a search by name cannot rule it out; \
             pass its `at:space/...` reference instead",
            sanitize_terminal(vault.as_str())
        ))),
    }
}

/// Resolves a vault argument: a full `at:space/...` reference, or the name of
/// a vault this device can open. A vault that fails to open and may carry
/// that name is an error, not a vault to pass over.
pub async fn resolve_vault<N, T, C>(engine: &Engine<N, T, C>, arg: &str) -> Result<VaultRef>
where
    N: dern_core::ports::Network,
    T: dern_core::ports::TrustStore,
    C: dern_core::ports::Clock,
{
    if arg.starts_with("at:space/") {
        return Ok(VaultRef::parse(arg)?);
    }
    let mut found = Vec::new();
    let mut unopened = UnopenedVaults::default();
    for vault in engine.list_vaults().await? {
        match engine.open_vault(&vault).await {
            Ok(view) => {
                if view.name.eq_ignore_ascii_case(arg) {
                    found.push(vault);
                }
            }
            Err(e) => {
                engine
                    .note_unopened_vault(&mut unopened, &vault, e, |view| {
                        view.name.eq_ignore_ascii_case(arg)
                    })
                    .await?;
            }
        }
    }
    check_unopened_vaults(
        unopened,
        &engine.identity().did,
        &found.iter().collect::<Vec<_>>(),
    )?;
    match found.len() {
        0 => bail!("no vault named {arg:?}; use `dern vault list`"),
        1 => Ok(found.remove(0)),
        _ => {
            let refs: Vec<String> = found
                .iter()
                .map(|v| sanitize_terminal(v.as_str()))
                .collect();
            bail!(
                "several vaults are named {arg:?}; pass one of:\n  {}",
                refs.join("\n  ")
            )
        }
    }
}

/// Resolves an account argument: a DID, or a handle.
pub async fn resolve_account(engine: &DernEngine, arg: &str) -> Result<String> {
    if arg.starts_with("did:") {
        return Ok(arg.to_owned());
    }
    Ok(dern_core::ports::Directory::resolve_handle(engine.network(), arg).await?)
}

/// The handle whose `_dern` TXT record may vouch for an account's root: only
/// one the user typed. Handles listed in the DID document come from the same
/// party that publishes the root, so their DNS is not an independent check.
fn dns_anchor_handle(handle_hint: Option<&str>) -> Option<String> {
    let handle = handle_hint?.trim().trim_start_matches('@');
    (!handle.is_empty() && !handle.starts_with("did:")).then(|| handle.to_owned())
}

/// Checks the `_dern.<handle>` TXT record of the handle the user gave for an
/// out-of-band root anchor matching `did` and its published anchor. Without
/// such a handle there is nothing independent to check, so it returns `None`
/// and the caller falls back to the fingerprint prompt.
pub async fn check_dns_anchor(
    engine: &DernEngine,
    did: &str,
    handle_hint: Option<&str>,
) -> Result<Option<(String, TrustAnchor)>> {
    let xrpc = Xrpc::new();
    check_dns_anchor_with(
        engine,
        did,
        handle_hint,
        &xrpc,
        "https://cloudflare-dns.com/dns-query",
    )
    .await
}

async fn check_dns_anchor_with<N, T, C>(
    engine: &Engine<N, T, C>,
    did: &str,
    handle_hint: Option<&str>,
    xrpc: &Xrpc,
    doh_endpoint: &str,
) -> Result<Option<(String, TrustAnchor)>>
where
    N: dern_core::ports::Network,
    T: dern_core::ports::TrustStore,
    C: dern_core::ports::Clock,
{
    let Some(handle) = dns_anchor_handle(handle_hint) else {
        return Ok(None);
    };
    let Some(dns_anchor) = resolve_dns_anchor_at(xrpc, doh_endpoint, &handle).await? else {
        return Ok(None);
    };
    if dns_anchor.did != did {
        bail!(
            "_dern.{} DNS TXT anchor names {}, expected {}",
            sanitize_terminal(&handle),
            sanitize_terminal(&dns_anchor.did),
            sanitize_terminal(did)
        );
    }
    let published = engine.published_anchor(did).await?;
    if dns_anchor != published {
        bail!(
            "_dern.{} DNS TXT anchor ({}) does not match published root ({})",
            sanitize_terminal(&handle),
            dns_anchor,
            published
        );
    }
    Ok(Some((handle, dns_anchor)))
}

/// Shows who an account is and, the first time, asks the user to confirm
/// its fingerprint out of band. When `dns_trust` is `true`, checks
/// `_dern.<handle>` TXT records first and fails closed on mismatch.
pub async fn confirm_account_with_dns(
    engine: &DernEngine,
    did: &str,
    handle_hint: Option<&str>,
    yes: bool,
    dns_trust: bool,
) -> Result<()> {
    let xrpc = Xrpc::new();
    confirm_account_with_dns_at(
        engine,
        did,
        handle_hint,
        yes,
        dns_trust,
        &xrpc,
        "https://cloudflare-dns.com/dns-query",
    )
    .await
}

async fn confirm_account_with_dns_at<N, T, C>(
    engine: &Engine<N, T, C>,
    did: &str,
    handle_hint: Option<&str>,
    yes: bool,
    dns_trust: bool,
    xrpc: &Xrpc,
    doh_endpoint: &str,
) -> Result<()>
where
    N: dern_core::ports::Network,
    T: dern_core::ports::TrustStore,
    C: dern_core::ports::Clock,
{
    let dns_verified = if dns_trust {
        check_dns_anchor_with(engine, did, handle_hint, xrpc, doh_endpoint).await?
    } else {
        None
    };
    if engine.is_confirmed(did).await? {
        engine.verified_account(did).await?;
        return Ok(());
    }
    if let Some((handle, dns_anchor)) = dns_verified {
        eprintln!(
            "Verified {} via _dern.{} DNS TXT anchor.",
            sanitize_terminal(did),
            sanitize_terminal(&handle)
        );
        engine.confirm_account(&dns_anchor).await?;
        return Ok(());
    }
    let anchor = engine.published_anchor(did).await?;
    eprintln!("First time sharing with {}.", sanitize_terminal(did));
    eprintln!("Fingerprint: {}", format_fingerprint(&anchor.fingerprint));
    eprintln!("Ask them to run `dern anchor` and check it matches.");
    if !(yes || confirm("Does it match?")?) {
        bail!("not confirmed; nothing was pinned");
    }
    engine.confirm_account(&anchor).await?;
    Ok(())
}

/// Confirms a vault's authority before joining: by `--trust`, by `--dns-trust`
/// (the `_dern.<handle>` TXT record of the owner's `handle`, as the user gave
/// it), or else by showing its fingerprint and asking.
pub async fn authority_anchor_with_dns(
    engine: &DernEngine,
    vault: &VaultRef,
    trust: Option<&str>,
    dns_trust: bool,
    handle: Option<&str>,
) -> Result<Option<TrustAnchor>> {
    let authority = vault.authority();
    if let Some(trust) = trust {
        let anchor = TrustAnchor::parse(trust)?;
        if anchor.did != authority {
            bail!(
                "the fingerprint is for {}, but {vault} belongs to {}",
                sanitize_terminal(&anchor.did),
                sanitize_terminal(authority)
            );
        }
        return Ok(Some(anchor));
    }
    if authority == engine.identity().did || engine.is_confirmed(authority).await? {
        return Ok(None);
    }
    if dns_trust
        && let Some((handle, dns_anchor)) = check_dns_anchor(engine, authority, handle).await?
    {
        eprintln!(
            "Verified {} via _dern.{} DNS TXT anchor.",
            sanitize_terminal(authority),
            sanitize_terminal(&handle)
        );
        return Ok(Some(dns_anchor));
    }
    let anchor = engine.published_anchor(authority).await?;
    eprintln!("This vault belongs to {}.", sanitize_terminal(authority));
    eprintln!("Fingerprint: {}", format_fingerprint(&anchor.fingerprint));
    eprintln!("Ask them to run `dern anchor` and check it matches.");
    if !confirm("Does it match?")? {
        bail!("not confirmed; nothing was pinned");
    }
    Ok(Some(anchor))
}

/// Tells the sharer how the recipient joins: with this account's anchor,
/// then the reference on the last line, for scripts.
pub async fn print_join(engine: &DernEngine, shared: &str, vault: &VaultRef) -> Result<()> {
    println!(
        "{shared} They join with `--trust {}`.",
        engine.trust_anchor().await?
    );
    println!("Send them this reference to join:\n  {vault}");
    Ok(())
}

/// Asks a yes/no question on the terminal.
pub fn confirm(question: &str) -> Result<bool> {
    use std::io::Write as _;
    eprint!("{question} [y/N] ");
    std::io::stderr().flush()?;
    let mut line = String::new();
    std::io::stdin().read_line(&mut line)?;
    Ok(line.trim().eq_ignore_ascii_case("y"))
}

/// Parses a duration like `90s`, `30m`, `12h`, `7d` or `2w` into seconds.
pub fn parse_duration(s: &str) -> Result<u64> {
    let s = s.trim();
    let split = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
    let (n, unit) = s.split_at(split);
    let n: u64 = n.parse().with_context(|| format!("bad duration {s:?}"))?;
    let mult = match unit {
        "" | "s" => 1,
        "m" => 60,
        "h" => 3600,
        "d" => 86_400,
        "w" => 604_800,
        _ => bail!("bad duration unit in {s:?}; use s, m, h, d or w"),
    };
    n.checked_mul(mult)
        .filter(|v| *v > 0)
        .with_context(|| format!("bad duration {s:?}"))
}

#[cfg(test)]
mod tests {
    use dern_core::engine::Engine;
    use dern_core::membership::Role;
    use dern_core::nsid;
    use dern_core::ports::memory::{MemoryNetwork, MemoryTrust};
    use dern_core::ports::{SpacePolicy, SystemClock};
    use dern_store::{OAuthSession, SessionConfig};
    use proptest::prelude::*;

    use super::{
        allow_insecure_plc, allow_insecure_xrpc, dns_anchor_handle, format_fingerprint,
        parse_duration, resolve_vault, revoke_oauth_session, sanitize_terminal,
        sanitize_terminal_keep_newlines,
    };

    /// Only a handle the user typed is checked for a `_dern` TXT anchor.
    /// With a DID alone there is no independent domain to ask, so the
    /// caller falls back to the fingerprint prompt.
    #[test]
    fn dns_anchors_come_only_from_handles_the_user_gave() {
        assert_eq!(dns_anchor_handle(None), None);
        assert_eq!(dns_anchor_handle(Some("did:plc:alice")), None);
        assert_eq!(dns_anchor_handle(Some(" @ ")), None);
        assert_eq!(
            dns_anchor_handle(Some("@alice.example.com")).as_deref(),
            Some("alice.example.com")
        );
    }

    proptest! {
        #[test]
        fn durations_never_panic_and_are_positive(s in ".*") {
            if let Ok(n) = parse_duration(&s) {
                prop_assert!(n > 0);
            }
        }

        #[test]
        fn durations_scale(n in 1u64..1_000_000) {
            prop_assert_eq!(parse_duration(&format!("{n}m")).unwrap(), n * 60);
            prop_assert_eq!(parse_duration(&format!("{n}d")).unwrap(), n * 86_400);
        }

        #[test]
        fn terminal_sanitization_leaves_no_control_chars(s in ".*") {
            let clean = sanitize_terminal(&s);
            prop_assert!(!clean.chars().any(char::is_control));
        }
    }

    #[test]
    fn durations() {
        assert_eq!(parse_duration("90").unwrap(), 90);
        assert_eq!(parse_duration("30m").unwrap(), 1800);
        assert_eq!(parse_duration("7d").unwrap(), 604_800);
        assert!(parse_duration("0h").is_err());
        assert!(parse_duration("1y").is_err());
        assert!(parse_duration("h").is_err());
        assert!(parse_duration("99999999999999999999w").is_err());
    }

    #[test]
    fn formats_fingerprints_into_four_char_blocks() {
        let fp = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        let grouped = format_fingerprint(fp);
        assert_eq!(grouped.split(' ').count(), 16);
        assert!(grouped.starts_with("0123 4567 89ab cdef "));
        assert_eq!(grouped.replace(' ', ""), fp);
    }

    #[test]
    fn escapes_ansi_and_c1_control_sequences() {
        let evil = "vault\x1b[2J\x1b]0;pwn\x07\r\n\u{9b}31m";
        let sanitized = sanitize_terminal(evil);
        assert!(!sanitized.chars().any(char::is_control));
        assert!(sanitized.contains("\\u{1b}"));
        assert!(sanitized.contains("\\u{9b}"));

        let multiline = "line1\x1b[31m\nline2\tcol\r\u{9b}0m";
        let kept = sanitize_terminal_keep_newlines(multiline);
        assert!(kept.contains('\n'));
        assert!(kept.contains('\t'));
        assert!(!kept.contains('\x1b'));
        assert!(!kept.contains('\r'));
        assert!(!kept.contains('\u{9b}'));
    }

    #[test]
    fn insecure_local_requires_loopback_or_devnet_and_isolates_plc_from_xrpc() {
        if std::env::var_os("DERN_DEVNET").is_none() {
            assert!(!allow_insecure_xrpc(None));
            assert!(!allow_insecure_xrpc(Some("http://example.com")));
            assert!(!allow_insecure_xrpc(Some("https://pds.example")));
            assert!(!allow_insecure_plc("https://plc.directory"));
        }
        assert!(allow_insecure_xrpc(Some("http://localhost:2583")));
        assert!(allow_insecure_xrpc(Some("http://127.0.0.1:2583")));
        assert!(allow_insecure_plc("http://127.0.0.1:2582"));
        if std::env::var_os("DERN_DEVNET").is_none() {
            assert!(!allow_insecure_xrpc(Some("https://pds.example")));
        }
    }

    #[tokio::test]
    async fn confirm_account_with_dns_checks_anchor_even_when_already_confirmed() {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

        let net = MemoryNetwork::new();
        let (alice, _) = Engine::test_account(
            net.client("did:plc:aliceaaaaaaaaaaaaaaaaaaa", "alice.test"),
            MemoryTrust::default(),
            SystemClock,
            "cli",
        )
        .await
        .unwrap();
        let (bob, _) = Engine::test_account(
            net.client("did:plc:bobbbbbbbbbbbbbbbbbbbbbb", "bob.example"),
            MemoryTrust::default(),
            SystemClock,
            "cli",
        )
        .await
        .unwrap();
        let bob_anchor = bob.trust_anchor().await.unwrap();
        // Pre-confirm bob.
        alice.confirm_account(&bob_anchor).await.unwrap();
        assert!(alice.is_confirmed(&bob_anchor.did).await.unwrap());

        // Mock DoH returning a conflicting anchor for another DID under bob.example.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let other_did = "did:plc:cccccccccccccccccccccccc";
        let fp = "01".repeat(32);
        let body = serde_json::json!({
            "Status": 0,
            "Answer": [{
                "name": "_dern.bob.example.",
                "type": 16,
                "data": format!("\"v=dern1; anchor={other_did}#{fp}\"")
            }]
        })
        .to_string();
        tokio::spawn(async move {
            if let Ok((mut s, _)) = listener.accept().await {
                let mut buf = [0u8; 2048];
                let _ = s.read(&mut buf).await;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: application/dns-json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = s.write_all(resp.as_bytes()).await;
            }
        });
        let doh = format!("http://localhost:{port}/dns-query");
        let xrpc = dern_atproto::Xrpc::new().with_insecure_local(true);
        let err = super::confirm_account_with_dns_at(
            &alice,
            &bob_anchor.did,
            Some("bob.example"),
            false,
            true,
            &xrpc,
            &doh,
        )
        .await
        .unwrap_err();
        assert!(err.to_string().contains("DNS TXT anchor"), "{err}");
    }

    /// A vault whose host makes it fail to open must not drop out of a
    /// search by name, or a same-named vault would be picked in its place.
    #[tokio::test]
    async fn resolve_vault_does_not_pass_over_a_vault_that_fails_to_open() {
        let net = MemoryNetwork::new();
        let (engine, _) = Engine::test_account(
            net.client("did:plc:alice", "alice.test"),
            MemoryTrust::default(),
            SystemClock,
            "cli",
        )
        .await
        .unwrap();
        let prod = engine
            .create_vault("Prod", SpacePolicy::Personal, None)
            .await
            .unwrap();
        engine
            .create_vault("Prod", SpacePolicy::Personal, None)
            .await
            .unwrap();
        let staging = engine
            .create_vault("Staging", SpacePolicy::Personal, None)
            .await
            .unwrap();
        engine.open_vault(&prod).await.unwrap();
        net.tamper(&prod, "did:plc:alice", |records| {
            records.retain(|(collection, _), _| collection != nsid::META);
        });

        let error = resolve_vault(&engine, "Prod").await.unwrap_err();
        assert!(
            error.to_string().contains(prod.as_str()),
            "the broken vault is named: {error:#}"
        );
        assert_eq!(resolve_vault(&engine, "Staging").await.unwrap(), staging);
    }

    /// A vault someone else owns that fails to open, with no copy on this
    /// device, stops a search that might find it, but not one that settles
    /// on a vault of this account's own: its owner, writers or host must not
    /// be able to stop every lookup by name.
    #[tokio::test]
    async fn a_joined_vault_that_fails_to_open_blocks_only_searches_it_could_change() {
        let net = MemoryNetwork::new();
        let alice_trust = MemoryTrust::default();
        let (alice, _) = Engine::test_account(
            net.client("did:plc:alice", "alice.test"),
            alice_trust.clone(),
            SystemClock,
            "cli",
        )
        .await
        .unwrap();
        let (bob, _) = Engine::test_account(
            net.client("did:plc:bob", "bob.test"),
            MemoryTrust::default(),
            SystemClock,
            "cli",
        )
        .await
        .unwrap();
        alice
            .confirm_account(&bob.trust_anchor().await.unwrap())
            .await
            .unwrap();
        bob.confirm_account(&alice.trust_anchor().await.unwrap())
            .await
            .unwrap();
        let prod = alice
            .create_vault("Prod", SpacePolicy::Personal, None)
            .await
            .unwrap();
        let mut shared = Vec::new();
        for name in ["Team", "Other"] {
            let vault = bob
                .create_vault(name, SpacePolicy::Members, None)
                .await
                .unwrap();
            bob.share(&vault, "did:plc:alice", Role::Writer, None)
                .await
                .unwrap();
            alice.join_vault(&vault, None).await.unwrap();
            shared.push(vault);
        }
        net.tamper(&shared[0], "did:plc:bob", |records| {
            records.retain(|(collection, _), _| collection != nsid::META);
        });
        // A fresh process on a device that no longer holds a copy of Team.
        alice_trust.purge_vault_data(&shared[0]).await.unwrap();
        let alice = Engine::new(
            net.client("did:plc:alice", "alice.test"),
            alice_trust,
            SystemClock,
            alice.identity().clone(),
        );

        assert_eq!(resolve_vault(&alice, "Prod").await.unwrap(), prod);
        for name in ["Team", "Other"] {
            let error = resolve_vault(&alice, name).await.unwrap_err();
            assert!(
                error.to_string().contains(shared[0].as_str()),
                "{name}: {error:#}"
            );
        }
    }

    /// Removing a profile revokes its OAuth refresh token at the
    /// authorization server, and asks nothing of a password session.
    #[tokio::test]
    async fn removed_oauth_sessions_are_revoked() {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut request = Vec::new();
            let mut buffer = [0u8; 4096];
            while !String::from_utf8_lossy(&request).contains("token_type_hint") {
                let read = stream.read(&mut buffer).await.unwrap();
                assert!(read > 0, "request ended early");
                request.extend_from_slice(&buffer[..read]);
            }
            stream
                .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\nconnection: close\r\n\r\n")
                .await
                .unwrap();
            String::from_utf8(request).unwrap()
        });
        let oauth_session = SessionConfig {
            pds: base.clone(),
            identifier: "did:plc:alice".into(),
            password: String::new(),
            plc: base.clone(),
            oauth: Some(OAuthSession {
                did: "did:plc:alice".into(),
                pds: base.clone(),
                issuer: base.clone(),
                token_endpoint: format!("{base}/token"),
                client_id: "http://localhost".into(),
                dpop_key: "BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc".into(),
                refresh_token: "the-refresh-token".into(),
                revocation_endpoint: Some(format!("{base}/revoke")),
                access_token: None,
                expires_at: None,
            }),
        };
        assert!(revoke_oauth_session(&oauth_session).await.unwrap());
        let request = server.await.unwrap();
        assert!(request.starts_with("POST /revoke "), "{request}");
        assert!(request.contains("token=the-refresh-token"), "{request}");

        let password_session = SessionConfig {
            pds: "http://127.0.0.1:9".into(),
            identifier: "alice.test".into(),
            password: "pw".into(),
            plc: "http://127.0.0.1:9".into(),
            oauth: None,
        };
        assert!(!revoke_oauth_session(&password_session).await.unwrap());
    }
}

/// Opens (creating if needed) the OAuth refresh lock file, owner-only.
fn open_lock_file(path: &Path) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    options.open(path)
}
