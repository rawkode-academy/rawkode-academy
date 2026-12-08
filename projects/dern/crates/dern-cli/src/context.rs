//! Loads this device's keyring, store, network session and working copy.

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use anyhow::{Context as _, Result, bail};
use dern_atproto::oauth::{self, GrantSink, Loopback, OAuthGrant};
use dern_atproto::{
    AtprotoNetwork, DidResolver as _, PlcResolver, Session, Xrpc, resolve_identity,
};
use dern_core::bundle::TrustAnchor;
use dern_core::engine::Engine;
use dern_core::keys::AccountKeys;
use dern_core::ports::SystemClock;
use dern_core::recovery::RecoveryKit;
use dern_core::vault::VaultRef;
use dern_cue::{CueEvaluator, Workspace};
use dern_store::{
    Keyring, KeyringContents, OAuthSession, PassphraseProtector, SessionConfig, TursoTrustStore,
};

use crate::LoginArgs;

/// The engine type the CLI runs.
pub type DernEngine = Engine<AtprotoNetwork, TursoTrustStore, SystemClock>;

/// Process-wide CLI context.
pub struct Ctx {
    home: PathBuf,
    passphrase: OnceLock<String>,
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
        }
    }

    fn passphrase(&self) -> Result<String> {
        if let Some(p) = self.passphrase.get() {
            return Ok(p.clone());
        }
        let p = match std::env::var("DERN_PASSPHRASE") {
            Ok(p) => p,
            Err(_) => {
                rpassword::prompt_password("Dern passphrase: ").context("reading passphrase")?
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
    /// OAuth refresh token is written back to the keyring at once.
    pub async fn network(&self, session: &SessionConfig) -> Result<AtprotoNetwork> {
        let xrpc = Xrpc::new();
        let s = if let Some(o) = &session.oauth {
            Session::oauth(xrpc, to_grant(o), None, Some(self.grant_sink()?))
                .await
                .context("resuming the OAuth session; run `dern login` to sign in again")?
        } else {
            Session::login(xrpc, &session.pds, &session.identifier, &session.password)
                .await
                .with_context(|| format!("signing in to {}", session.pds))?
        };
        Ok(AtprotoNetwork::new(
            s,
            Arc::new(PlcResolver::new(&session.plc)),
        ))
    }

    /// Saves rotated refresh tokens into the keyring's stored session.
    fn grant_sink(&self) -> Result<GrantSink> {
        let path = self.home.join("keyring.json");
        let passphrase = self.passphrase()?;
        Ok(Arc::new(move |grant: &OAuthGrant| {
            let ring = Keyring::new(&path, PassphraseProtector::new(passphrase.clone()));
            let Ok(mut contents) = ring.load() else {
                return;
            };
            let Some(stored) = contents.session.as_mut().and_then(|s| s.oauth.as_mut()) else {
                // Not saved yet (first sign-in): the caller saves the session.
                return;
            };
            if stored.did == grant.did {
                *stored = from_grant(grant);
                if let Err(e) = ring.save(&contents) {
                    eprintln!("warning: could not save the refreshed OAuth session: {e}");
                }
            }
        }))
    }

    /// Signs in afresh: with OAuth in a browser, or with a password on a
    /// test network.
    pub async fn sign_in(&self, login: &LoginArgs) -> Result<AtprotoNetwork> {
        let xrpc = Xrpc::new();
        let resolver = Arc::new(PlcResolver::new(&login.plc));
        let did = resolve_identity(&xrpc, login.pds.as_deref(), &login.handle)
            .await
            .with_context(|| format!("resolving {}", login.handle))?;
        let session = if let Some(password) = &login.password {
            let pds = match &login.pds {
                Some(p) => p.clone(),
                None => resolver.pds_endpoint(&did).await?,
            };
            Session::login(xrpc, &pds, &login.handle, password)
                .await
                .with_context(|| format!("signing in to {pds}"))?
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
                "To let Dern use {did}, open this link and approve:\n\n  {}\n",
                auth.url()
            );
            open_browser(auth.url());
            eprintln!("Waiting for approval...");
            let query = loopback.wait(Duration::from_mins(10)).await?;
            let (grant, access) = auth.complete(&xrpc, &query).await?;
            Session::oauth(xrpc, grant, Some(access), None).await?
        };
        if session.did() != did {
            bail!("signed in as {}, not {did}", session.did());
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

/// Attaches the CUE evaluator to an engine.
pub fn wire(engine: DernEngine) -> DernEngine {
    engine.with_evaluator(Arc::new(CueEvaluator))
}

/// Reads the recovery kit from `DERN_RECOVERY_KIT`, or asks for it.
pub fn recovery_kit() -> Result<RecoveryKit> {
    let raw = match std::env::var("DERN_RECOVERY_KIT") {
        Ok(k) => k,
        Err(_) => rpassword::prompt_password("Recovery kit: ").context("reading recovery kit")?,
    };
    Ok(RecoveryKit::parse(&raw)?)
}

/// The account keys, from the recovery kit.
pub fn account_keys() -> Result<AccountKeys> {
    Ok(recovery_kit()?.account_keys())
}

fn to_grant(o: &OAuthSession) -> OAuthGrant {
    OAuthGrant {
        did: o.did.clone(),
        pds: o.pds.clone(),
        issuer: o.issuer.clone(),
        token_endpoint: o.token_endpoint.clone(),
        client_id: o.client_id.clone(),
        dpop_key: o.dpop_key.clone(),
        refresh_token: o.refresh_token.clone(),
    }
}

fn from_grant(g: &OAuthGrant) -> OAuthSession {
    OAuthSession {
        did: g.did.clone(),
        pds: g.pds.clone(),
        issuer: g.issuer.clone(),
        token_endpoint: g.token_endpoint.clone(),
        client_id: g.client_id.clone(),
        dpop_key: g.dpop_key.clone(),
        refresh_token: g.refresh_token.clone(),
    }
}

/// Tries to open `url` in a browser; the link is printed either way.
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
    let _ = std::process::Command::new(opener)
        .arg(url)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}

/// Resolves a vault argument: a full `at:space/...` reference, or the name of
/// a vault this device can open.
pub async fn resolve_vault(engine: &DernEngine, arg: &str) -> Result<VaultRef> {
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
        0 => bail!("no vault named {arg:?}; use `dern vault list`"),
        1 => Ok(found.remove(0)),
        _ => {
            let refs: Vec<String> = found.iter().map(ToString::to_string).collect();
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

/// Shows who an account is and, the first time, asks the user to confirm
/// its fingerprint out of band. The root key is pinned only after a yes;
/// later the pinned key is enforced.
pub async fn confirm_account(engine: &DernEngine, did: &str, yes: bool) -> Result<()> {
    if engine.is_confirmed(did).await? {
        engine.verified_account(did).await?;
        return Ok(());
    }
    let anchor = engine.published_anchor(did).await?;
    eprintln!("First time sharing with {did}.");
    eprintln!("Fingerprint: {}", anchor.fingerprint);
    eprintln!("Ask them to run `dern anchor` and check it matches.");
    if !(yes || confirm("Does it match?")?) {
        bail!("not confirmed; nothing was pinned");
    }
    engine.confirm_account(&anchor).await?;
    Ok(())
}

/// Confirms a vault's authority before joining: by the `--trust` anchor if
/// given, or else by showing its fingerprint and asking. Returns the anchor
/// to join with, or `None` if the authority is already confirmed.
pub async fn authority_anchor(
    engine: &DernEngine,
    vault: &VaultRef,
    trust: Option<&str>,
) -> Result<Option<TrustAnchor>> {
    let authority = vault.authority();
    if let Some(trust) = trust {
        return Ok(Some(TrustAnchor::parse(trust)?));
    }
    if authority == engine.identity().did || engine.is_confirmed(authority).await? {
        return Ok(None);
    }
    let anchor = engine.published_anchor(authority).await?;
    eprintln!("This vault belongs to {authority}.");
    eprintln!("Fingerprint: {}", anchor.fingerprint);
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
    use proptest::prelude::*;

    use super::parse_duration;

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
}
