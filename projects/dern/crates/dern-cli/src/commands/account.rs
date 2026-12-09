//! `dern init`, `dern recover`, `dern login`, `dern passwd`, `dern anchor`, `dern kit` and `dern account`.

use std::io::{IsTerminal as _, Write as _};
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, bail};
use clap::Subcommand;
use dern_atproto::AtprotoNetwork;
use dern_core::device::{DeviceEvent, DeviceState};
use dern_core::engine::{Engine, PERSONAL_SKEY};
use dern_core::fsm::StateMachine as _;
use dern_core::nsid;
use dern_core::ports::{Publisher as _, SystemClock};
use dern_core::recovery::RecoveryKit;
use dern_core::vault::VaultRef;
use dern_cue::core_types;
use dern_store::{
    AccountProfile, Keyring, KeyringContents, PassphraseProtector, SessionConfig, TursoTrustStore,
    sealed_scheme,
};
use zeroize::Zeroizing;

use crate::commands::config::report_pull;
use crate::context::{
    self, Ctx, DernEngine, format_fingerprint, print_json, sanitize_terminal, wire,
};
use crate::{LoginArgs, OptionalLoginArgs};

/// Multi-account profile subcommands (`dern account ...`).
#[derive(Subcommand)]
pub enum AccountCommand {
    /// List enrolled account profiles stored in this device's keyring.
    List,
    /// Show the currently active account profile.
    Current,
    /// Switch the active account profile to `<did>`.
    Switch {
        /// Account DID (`did:plc:...` or `did:web:...`).
        did: String,
    },
    /// Remove an account profile from this device's keyring.
    Remove {
        /// Account DID (`did:plc:...` or `did:web:...`).
        did: String,
    },
    /// Delete all Dern public records and owned spaces from the account's PDS.
    ///
    /// Works either from an enrolled device (using the active profile's keyring
    /// session) or from a fresh device via `--handle` (OAuth loopback sign-in,
    /// or `--password` on test networks).
    #[command(name = "purge-pds")]
    PurgePds {
        #[command(flatten)]
        login: OptionalLoginArgs,
        /// Inspect and print what would be deleted without modifying the PDS or local state.
        #[arg(long)]
        dry_run: bool,
        /// Keep local keyring, trust store, and agent state after purging the PDS.
        #[arg(long)]
        keep_local: bool,
        /// Confirm deletion non-interactively by passing the exact target DID.
        #[arg(long, value_name = "DID")]
        confirm: Option<String>,
    },
}

pub(crate) fn default_profile_label(session: Option<&SessionConfig>, is_first: bool) -> String {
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

fn resolve_profile_did(contents: &KeyringContents, arg: &str) -> dern_core::Result<String> {
    let trimmed = arg.trim();
    if contents.profiles().contains_key(trimmed) {
        return Ok(trimmed.to_owned());
    }
    if !trimmed.starts_with("did:") {
        let mut matches: Vec<&str> = contents
            .profiles()
            .values()
            .filter(|p| {
                p.label.eq_ignore_ascii_case(trimmed)
                    || p.session
                        .as_ref()
                        .is_some_and(|s| s.identifier.eq_ignore_ascii_case(trimmed))
            })
            .map(|p| p.did.as_str())
            .collect();
        matches.sort_unstable();
        matches.dedup();
        if matches.len() == 1 {
            return Ok(matches[0].to_owned());
        }
        if matches.len() > 1 {
            return Err(dern_core::Error::Protocol(format!(
                "multiple account profiles match {trimmed:?}; pass the DID directly"
            )));
        }
    }
    Err(dern_core::Error::NotFound(format!(
        "account profile {trimmed}"
    )))
}

/// Runs `dern account ...`.
#[allow(clippy::too_many_lines)] // flat subcommand dispatcher across account commands
pub async fn run_account(ctx: &Ctx, cmd: AccountCommand) -> Result<i32> {
    if let AccountCommand::PurgePds {
        login,
        dry_run,
        keep_local,
        confirm,
    } = cmd
    {
        return purge_pds(ctx, &login, dry_run, keep_local, confirm.as_deref()).await;
    }

    if sealed_scheme(&ctx.keyring_path())?.is_none() {
        match cmd {
            AccountCommand::List => {
                if ctx.is_json() {
                    print_json(&serde_json::json!([]))?;
                } else {
                    println!("No account profiles configured.");
                }
                return Ok(0);
            }
            AccountCommand::Current
            | AccountCommand::Switch { .. }
            | AccountCommand::Remove { .. } => {
                bail!(
                    "this device is not set up; run `dern init`, `dern recover` or `dern device join`"
                );
            }
            AccountCommand::PurgePds { .. } => unreachable!("handled above"),
        }
    }
    let ring = ctx.keyring()?;
    match cmd {
        AccountCommand::PurgePds { .. } => unreachable!("handled above"),
        AccountCommand::List => {
            let mut contents = ring.load()?;
            contents.sync_active_profile();
            if ctx.is_json() {
                let arr: Vec<serde_json::Value> = contents
                    .profiles()
                    .iter()
                    .map(|(did, profile)| {
                        serde_json::json!({
                            "did": did,
                            "label": profile.label,
                            "handle": profile.session.as_ref().map(|s| s.identifier.as_str()).filter(|s| !s.is_empty()),
                            "deviceId": profile.identity.as_ref().map(|id| id.device.id().0),
                            "state": profile.state.state_name(),
                            "active": contents.active_did.as_deref() == Some(did.as_str()),
                        })
                    })
                    .collect();
                print_json(&serde_json::Value::Array(arr))?;
                return Ok(0);
            }
            if contents.profiles().is_empty() {
                println!("No account profiles configured.");
                return Ok(0);
            }
            for (did, profile) in contents.profiles() {
                let marker = if contents.active_did.as_deref() == Some(did.as_str()) {
                    "*"
                } else {
                    " "
                };
                let handle = profile
                    .session
                    .as_ref()
                    .map(|s| s.identifier.as_str())
                    .filter(|s| !s.is_empty())
                    .unwrap_or("-");
                let device = profile
                    .identity
                    .as_ref()
                    .map_or_else(|| "-".to_owned(), |id| id.device.id().to_string());
                println!(
                    "{marker} {}  {:<20}  handle={}  device={}  state={}",
                    sanitize_terminal(did),
                    sanitize_terminal(&profile.label),
                    sanitize_terminal(handle),
                    sanitize_terminal(&device),
                    profile.state.state_name(),
                );
            }
            Ok(0)
        }
        AccountCommand::Current => {
            let mut contents = ring.load()?;
            contents.sync_active_profile();
            let profile = contents.active_profile().context(
                "no active account profile; run `dern init`, `dern recover` or `dern device join`",
            )?;
            if ctx.is_json() {
                print_json(&serde_json::json!({
                    "did": profile.did,
                    "label": profile.label,
                    "handle": profile.session.as_ref().map(|s| s.identifier.as_str()).filter(|s| !s.is_empty()),
                    "pds": profile.session.as_ref().map(|s| s.pds.as_str()),
                    "deviceName": profile.identity.as_ref().map(|id| id.name.as_str()),
                    "deviceId": profile.identity.as_ref().map(|id| id.device.id().0),
                    "state": profile.state.state_name(),
                }))?;
                return Ok(0);
            }
            println!("DID:    {}", sanitize_terminal(&profile.did));
            println!("Label:  {}", sanitize_terminal(&profile.label));
            if let Some(session) = &profile.session {
                if !session.identifier.is_empty() {
                    println!("Handle: {}", sanitize_terminal(&session.identifier));
                }
                println!("PDS:    {}", sanitize_terminal(&session.pds));
            }
            if let Some(id) = &profile.identity {
                println!(
                    "Device: {} ({})",
                    sanitize_terminal(&id.name),
                    id.device.id()
                );
            }
            println!("State:  {}", profile.state.state_name());
            Ok(0)
        }
        AccountCommand::Switch { did } => {
            let profile = ring.update(|c| {
                c.sync_active_profile();
                let target = resolve_profile_did(c, &did)?;
                c.switch_profile(&target)?;
                Ok(c.active_profile().cloned())
            })?;
            let profile = profile.context("switched profile missing")?;
            let sock = dern_agent::socket_path_for_home(ctx.home());
            if let Ok(mut client) = dern_agent::AgentClient::connect(&sock).await
                && let Ok(status) = client.status().await
                && status.unlocked
                && client.switch_profile(&profile.did).await.is_err()
            {
                let _ = client.lock().await;
            }
            println!(
                "Switched active account to {} ({}).",
                sanitize_terminal(&profile.did),
                sanitize_terminal(&profile.label)
            );
            Ok(0)
        }
        AccountCommand::Remove { did } => {
            let (removed_did, next_active) = ring.update(|c| {
                c.sync_active_profile();
                let target = resolve_profile_did(c, &did)?;
                c.remove_profile(&target).ok_or_else(|| {
                    dern_core::Error::NotFound(format!("account profile {target}"))
                })?;
                Ok((target, c.active_did.clone()))
            })?;
            let sock = dern_agent::socket_path_for_home(ctx.home());
            if let Ok(mut client) = dern_agent::AgentClient::connect(&sock).await {
                let _ = client.lock().await;
            }
            println!(
                "Removed account profile {}.",
                sanitize_terminal(&removed_did)
            );
            if let Some(next) = next_active {
                println!("Active account is now {}.", sanitize_terminal(&next));
            } else {
                println!("No account profiles remain in keyring.");
            }
            Ok(0)
        }
    }
}

fn selected_types(arg: &str) -> Result<Vec<&str>> {
    Ok(match arg.trim() {
        "all" => core_types::names(),
        "none" | "" => vec![],
        list => {
            let wanted: Vec<&str> = list
                .split(',')
                .map(str::trim)
                .map(|t| t.trim_start_matches('#'))
                .collect();
            if let Err(unknown) = core_types::module_with(&wanted) {
                bail!(
                    "unknown core type(s): {}; known: {}",
                    unknown.join(", "),
                    core_types::names().join(", ")
                );
            }
            wanted
        }
    })
}

fn personal(did: &str) -> Result<VaultRef> {
    Ok(VaultRef::parse(&format!(
        "at:space/{did}/{}/{PERSONAL_SKEY}",
        nsid::VAULT_SPACE
    ))?)
}

async fn pull_into(ctx: &Ctx, engine: &DernEngine, dir: &Path) -> Result<()> {
    let ws = ctx.workspace(Some(dir))?;
    let outcomes = ws.pull(engine, false).await?;
    ctx.set_workspace(dir)?;
    report_pull(&outcomes);
    println!("Working copy: {}", ws.root().display());
    Ok(())
}

/// How many times `init` asks for the kit back before giving up.
const KIT_CONFIRM_ATTEMPTS: usize = 3;

/// Shows the new recovery kit and waits until the user types its last group
/// back. Nothing has been published yet, so giving up loses nothing.
pub(crate) fn show_and_confirm_kit(kit: &RecoveryKit) -> Result<()> {
    use std::io::{BufRead as _, Write as _};
    let shown = kit.display();
    println!("Recovery kit. Write it down and keep it offline: it is shown once,");
    println!("and you need it to add devices, revoke devices and recover.");
    println!("  {}", shown.as_str());
    println!();
    let last = &shown[shown.len() - 4..];
    let stdin = std::io::stdin();
    for _ in 0..KIT_CONFIRM_ATTEMPTS {
        eprint!("To confirm you saved it, type the last group of the kit: ");
        std::io::stderr().flush()?;
        let mut line = Zeroizing::new(String::new());
        if stdin.lock().read_line(&mut line)? == 0 {
            break;
        }
        if line.trim().eq_ignore_ascii_case(last) {
            return Ok(());
        }
        eprintln!("That does not match the kit.");
    }
    bail!(
        "the recovery kit was not confirmed, so nothing was set up; run `dern init` again \
         for a new kit"
    )
}

/// Creates account keys, sets up this device and the working copy. Refuses
/// an account that already uses Dern, and publishes nothing until the user
/// has confirmed the recovery kit (or created the 2SKD Secret Key + Master Password).
pub async fn init(
    ctx: &Ctx,
    login: &LoginArgs,
    device_name: &str,
    dir: &Path,
    core_types_arg: &str,
    two_skd: bool,
) -> Result<i32> {
    let types = selected_types(core_types_arg)?;
    let ring = ctx.setup_keyring()?;
    let mut contents = ring.load()?;
    contents.sync_active_profile();
    let fresh_device = contents.profiles().is_empty() && contents.identity.is_none();
    if fresh_device {
        ctx.discard_store()?;
    }
    let net = ctx.sign_in(login).await?;
    let did = net.did().to_owned();
    if contents.profile(&did).is_some_and(|p| p.identity.is_some()) {
        bail!(
            "account {} is already set up on this device ({})",
            sanitize_terminal(&did),
            ring.path().display()
        );
    }
    DernEngine::ensure_new_account(&net).await?;

    let store = ctx.store(&contents).await?;
    let db_key = contents.db_key.clone();
    let engine = if two_skd {
        let master_pw = context::master_password(true, "Master Password: ")?;
        let (engine, secret_key) =
            Engine::init_account_2skd(net, store, SystemClock, &master_pw, device_name).await?;
        let sk_display = secret_key.display();
        println!("Secret Key (DERN-A1). Save this offline or run `dern kit pdf --out kit.pdf`:");
        println!("  {}", sk_display.as_str());
        println!();
        engine
    } else {
        let kit = RecoveryKit::generate();
        show_and_confirm_kit(&kit)?;
        Engine::init_account_with_kit(net, store, SystemClock, &kit, device_name).await?
    };
    let engine = wire(engine);

    let me = engine.identity().clone();
    let session = Ctx::session_config(engine.network(), login).await;
    ring.update(|c| {
        c.sync_active_profile();
        if c.profile(&me.did).is_some_and(|p| p.identity.is_some()) {
            return Err(dern_core::Error::Protocol(
                "this account is already set up on this device".into(),
            ));
        }
        let (state, _) = DeviceState::Fresh.handle(DeviceEvent::InitAccount {
            did: me.did.clone(),
            device: me.device.id(),
        })?;
        if c.profiles().is_empty() && c.identity.is_none() {
            c.db_key = db_key;
        }
        let label = default_profile_label(Some(&session), c.profiles().is_empty());
        c.add_profile(AccountProfile::new(
            label,
            me.did.clone(),
            Some(me.clone()),
            state,
            Some(session),
        ))?;
        c.switch_profile(&me.did)?;
        Ok(())
    })?;

    let module = core_types::module_with(&types).expect("validated above");
    engine.put_config(&personal(&me.did)?, module, None).await?;

    println!("Dern is set up for {}.", sanitize_terminal(&me.did));
    println!(
        "Device: {} ({})",
        sanitize_terminal(device_name),
        me.device.id()
    );
    let anchor = engine.trust_anchor().await?;
    println!("Trust anchor: {anchor}");
    println!("Fingerprint:  {}", format_fingerprint(&anchor.fingerprint));
    pull_into(ctx, &engine, dir).await?;
    Ok(0)
}

/// Sets up this device from a recovery kit or 2SKD (`--2skd`).
pub async fn recover(
    ctx: &Ctx,
    login: &LoginArgs,
    device_name: &str,
    dir: &Path,
    two_skd: bool,
) -> Result<i32> {
    let ring = ctx.setup_keyring()?;
    let mut contents = ring.load()?;
    contents.sync_active_profile();
    let fresh_device = contents.profiles().is_empty() && contents.identity.is_none();
    let (engine, failed) = if two_skd {
        let master_pw = context::master_password(false, "Master Password: ")?;
        let sk = context::secret_key()?;
        let net = ctx.sign_in(login).await?;
        let did = net.did().to_owned();
        if contents.profile(&did).is_some_and(|p| p.identity.is_some()) {
            bail!(
                "account {} is already set up on this device ({})",
                sanitize_terminal(&did),
                ring.path().display()
            );
        }
        if fresh_device {
            ctx.discard_store()?;
        }
        let store = ctx.store(&contents).await?;
        Engine::recover_2skd(net, store, SystemClock, &master_pw, &sk, device_name).await?
    } else {
        let kit = context::recovery_kit()?;
        let net = ctx.sign_in(login).await?;
        let did = net.did().to_owned();
        if contents.profile(&did).is_some_and(|p| p.identity.is_some()) {
            bail!(
                "account {} is already set up on this device ({})",
                sanitize_terminal(&did),
                ring.path().display()
            );
        }
        if fresh_device {
            ctx.discard_store()?;
        }
        let store = ctx.store(&contents).await?;
        Engine::recover(net, store, SystemClock, &kit, device_name).await?
    };
    let db_key = contents.db_key.clone();
    let engine = wire(engine);
    let me = engine.identity().clone();
    let session = Ctx::session_config(engine.network(), login).await;
    ring.update(|c| {
        c.sync_active_profile();
        if c.profile(&me.did).is_some_and(|p| p.identity.is_some()) {
            return Err(dern_core::Error::Protocol(
                "this account is already set up on this device".into(),
            ));
        }
        let (state, _) = DeviceState::Fresh.handle(DeviceEvent::InitAccount {
            did: me.did.clone(),
            device: me.device.id(),
        })?;
        if c.profiles().is_empty() && c.identity.is_none() {
            c.db_key = db_key;
        }
        let label = default_profile_label(Some(&session), c.profiles().is_empty());
        c.add_profile(AccountProfile::new(
            label,
            me.did.clone(),
            Some(me.clone()),
            state,
            Some(session),
        ))?;
        c.switch_profile(&me.did)?;
        Ok(())
    })?;
    println!(
        "Recovered {} on new device {}.",
        sanitize_terminal(&me.did),
        me.device.id()
    );
    for (vault, why) in &failed {
        eprintln!(
            "warning: could not open {}: {}",
            sanitize_terminal(vault.as_str()),
            sanitize_terminal(why)
        );
    }
    pull_into(ctx, &engine, dir).await?;
    println!("Revoke lost devices with `dern device revoke <id>`.");
    Ok(0)
}

/// Signs an enrolled device in to its PDS again and stores the new session.
pub async fn login(ctx: &Ctx, login: &LoginArgs) -> Result<i32> {
    if sealed_scheme(&ctx.keyring_path())?.is_none() {
        bail!("this device is not set up; use `dern init`, `dern recover` or `dern device join`");
    }
    let ring = ctx.keyring()?;
    let mut contents = ring.load()?;
    contents.sync_active_profile();
    if contents.profiles().is_empty() && contents.identity.is_none() {
        bail!("this device is not set up; use `dern init`, `dern recover` or `dern device join`");
    }
    let net = ctx.sign_in(login).await?;
    let did = net.session().did().to_owned();
    if contents
        .profile(&did)
        .and_then(|p| p.identity.as_ref())
        .is_none()
    {
        bail!(
            "signed in as {}, which is not set up on this device",
            sanitize_terminal(&did),
        );
    }
    let session = Ctx::session_config(&net, login).await;
    ring.update(|c| {
        c.sync_active_profile();
        let profile = c
            .profiles
            .get_mut(&did)
            .ok_or_else(|| dern_core::Error::NotFound(format!("account profile {did}")))?;
        profile.session = Some(session);
        if c.active_did.as_deref() == Some(did.as_str()) {
            c.sync_active_profile();
        }
        Ok(())
    })?;
    println!(
        "Signed in as {} on {}.",
        sanitize_terminal(&did),
        sanitize_terminal(net.session().pds())
    );
    Ok(0)
}

/// Changes the passphrase protecting this device's keyring atomically via `Keyring::rekey`.
pub fn passwd(ctx: &Ctx) -> Result<i32> {
    if sealed_scheme(&ctx.keyring_path())?.is_none() {
        bail!("this device is not set up; use `dern init`, `dern recover` or `dern device join`");
    }
    let ring = ctx.keyring()?;
    let contents = ring.load()?;
    if contents.identity.is_none() {
        bail!("this device is not set up; use `dern init`, `dern recover` or `dern device join`");
    }
    drop(contents);

    let mut new_pass = if let Ok(p) = std::env::var("DERN_NEW_PASSPHRASE") {
        Zeroizing::new(p)
    } else {
        let p = Zeroizing::new(
            rpassword::prompt_password("New Dern passphrase: ")
                .context("reading new passphrase")?,
        );
        if p.is_empty() {
            bail!("an empty passphrase is not allowed");
        }
        let confirm = Zeroizing::new(
            rpassword::prompt_password("Confirm new passphrase: ")
                .context("reading passphrase confirmation")?,
        );
        if *p != *confirm {
            bail!("passphrases do not match");
        }
        p
    };
    if new_pass.is_empty() {
        bail!("an empty passphrase is not allowed");
    }
    let protector = PassphraseProtector::new(std::mem::take(&mut *new_pass))?;
    drop(new_pass);
    ring.rekey(&protector, |_| Ok(()))?;
    println!("Passphrase updated.");
    Ok(0)
}

/// Rotates the 2SKD Master Password without changing the Secret Key or vault keys.
pub async fn passwd_master(ctx: &Ctx) -> Result<i32> {
    let (engine, _) = ctx.engine().await?;
    let old_pw = context::master_password(false, "Current Master Password: ")?;
    let new_pw = context::new_master_password()?;
    let sk = context::secret_key()?;
    engine.rotate_master_password(&old_pw, &new_pw, &sk).await?;
    println!("Master Password updated.");
    Ok(0)
}

/// Prints the trust anchor.
pub async fn anchor(ctx: &Ctx) -> Result<i32> {
    let (engine, _) = ctx.engine().await?;
    let anchor = engine.trust_anchor().await?;
    if ctx.is_json() {
        print_json(&serde_json::json!({
            "anchor": anchor.to_string(),
            "did": anchor.did,
            "fingerprint": anchor.fingerprint,
            "formattedFingerprint": format_fingerprint(&anchor.fingerprint),
        }))?;
    } else {
        println!("{anchor}");
        if std::io::stderr().is_terminal() {
            eprintln!("Fingerprint: {}", format_fingerprint(&anchor.fingerprint));
        }
    }
    Ok(0)
}

/// Checks a recovery kit (`DERN_RECOVERY_KIT`, or asked for) against this
/// account's published root, without using it for anything.
pub async fn kit_verify(ctx: &Ctx) -> Result<i32> {
    let (engine, _) = ctx.engine().await?;
    let kit = context::recovery_kit()?;
    engine.verify_kit(&kit).await?;
    drop(kit);
    println!(
        "This recovery kit belongs to {}.",
        sanitize_terminal(&engine.identity().did)
    );
    Ok(0)
}

/// Exports a printable Emergency Kit PDF containing the 2SKD Secret Key QR code.
pub async fn kit_pdf(ctx: &Ctx, out: &Path, handle: Option<&str>) -> Result<i32> {
    let (engine, contents) = ctx.engine().await?;
    let sk = context::secret_key()?;
    let resolved_handle = handle
        .map(str::to_owned)
        .or_else(|| {
            contents
                .session
                .as_ref()
                .map(|s| s.identifier.clone())
                .filter(|s| !s.is_empty())
        })
        .unwrap_or_else(|| engine.identity().did.clone());
    let pdf = engine
        .export_emergency_kit_pdf(&resolved_handle, &sk)
        .await?;
    context::write_private_new(out, &pdf)
        .with_context(|| format!("writing Emergency Kit PDF to {}", out.display()))?;
    println!("Wrote Emergency Kit PDF to {}.", out.display());
    Ok(0)
}

/// Lists synced verified contacts from the Personal vault.
pub async fn contacts_list(ctx: &Ctx) -> Result<i32> {
    let (engine, _) = ctx.engine().await?;
    let contacts = engine.synced_contacts().await?;
    if ctx.is_json() {
        let mut arr = Vec::new();
        for (did, fp) in &contacts {
            let confirmed = engine.is_confirmed(did).await?;
            arr.push(serde_json::json!({
                "did": did,
                "fingerprint": fp,
                "confirmed": confirmed,
            }));
        }
        print_json(&serde_json::Value::Array(arr))?;
        return Ok(0);
    }
    for (did, fp) in &contacts {
        let confirmed = if engine.is_confirmed(did).await? {
            "pinned"
        } else {
            "unpinned"
        };
        println!(
            "{}  {}  [{confirmed}]",
            sanitize_terminal(did),
            sanitize_terminal(fp)
        );
    }
    Ok(0)
}

/// Syncs and auto-imports verified contacts from the Personal vault.
pub async fn contacts_sync(ctx: &Ctx) -> Result<i32> {
    let (engine, _) = ctx.engine().await?;
    let count = engine.sync_contacts().await?;
    println!("Synced {count} verified contact(s).");
    Ok(0)
}

#[derive(Debug, Default)]
struct LocalWipeOutcome {
    local_wiped: bool,
    keyring_removed: bool,
    db_removed: bool,
    remaining_profiles: Option<usize>,
}

fn keyring_lock_path(path: &Path) -> PathBuf {
    let mut os = path.as_os_str().to_owned();
    os.push(".lock");
    PathBuf::from(os)
}

fn remove_file_if_present(path: &Path) -> Result<bool> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e).with_context(|| format!("removing {}", path.display())),
    }
}

fn is_auth_refresh_failure(err: &dern_core::Error) -> bool {
    matches!(
        err,
        dern_core::Error::NotAuthorized(_)
            | dern_core::Error::Port {
                port: "session-expired",
                ..
            }
    )
}

async fn resolve_purge_network(
    ctx: &Ctx,
    login: &OptionalLoginArgs,
) -> Result<(
    AtprotoNetwork,
    dern_atproto::PdsPurgePlan,
    Option<Keyring<PassphraseProtector>>,
)> {
    let explicit_handle = login
        .handle
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let has_keyring = sealed_scheme(&ctx.keyring_path())?.is_some();

    if explicit_handle.is_some() || !has_keyring {
        if explicit_handle.is_none() {
            bail!(
                "this device is not set up; pass --handle <HANDLE_OR_DID> to sign in and purge a PDS, or run `dern init`"
            );
        }
        let login_args = login.to_login_args("", None);
        let net = ctx.sign_in(&login_args).await?;
        let plan = net.plan_purge_pds().await?;
        return Ok((net, plan, None));
    }

    let ring = ctx.keyring()?;
    let mut contents = ring.load()?;
    contents.sync_active_profile();
    let profile = contents
        .active_profile()
        .cloned()
        .context("no active account profile; pass --handle <HANDLE_OR_DID> or run `dern init`")?;
    let expected_did = profile.did.clone();

    let (net, plan) = if let Some(mut sess) = profile.session.clone() {
        if let Some(pds) = &login.pds {
            sess.pds.clone_from(pds);
        }
        if let Some(plc) = &login.plc {
            sess.plc.clone_from(plc);
        }
        if let Some(pw) = &login.password {
            sess.password.clone_from(pw);
            sess.oauth = None;
        }
        let fallback_handle = if sess.identifier.trim().is_empty() {
            expected_did.as_str()
        } else {
            sess.identifier.as_str()
        };
        let fallback_login = LoginArgs {
            handle: fallback_handle.to_owned(),
            pds: login.pds.clone().or_else(|| Some(sess.pds.clone())),
            password: login.password.clone(),
            plc: login.plc.clone().unwrap_or_else(|| sess.plc.clone()),
        };

        match ctx.network(&sess).await {
            Ok(net) => match net.plan_purge_pds().await {
                Ok(plan) => (net, plan),
                Err(err)
                    if sess.oauth.is_some()
                        && login.password.is_none()
                        && is_auth_refresh_failure(&err) =>
                {
                    if !ctx.is_json() {
                        eprintln!(
                            "Stored OAuth session expired or was revoked ({}); signing in again...",
                            sanitize_terminal(&err.to_string())
                        );
                    }
                    let fresh_net = ctx.sign_in(&fallback_login).await?;
                    let plan = fresh_net.plan_purge_pds().await?;
                    (fresh_net, plan)
                }
                Err(err) => return Err(err.into()),
            },
            Err(err) if sess.oauth.is_some() && login.password.is_none() => {
                if !ctx.is_json() {
                    eprintln!(
                        "Could not resume stored OAuth session ({}); signing in again...",
                        sanitize_terminal(&err.to_string())
                    );
                }
                let fresh_net = ctx.sign_in(&fallback_login).await?;
                let plan = fresh_net.plan_purge_pds().await?;
                (fresh_net, plan)
            }
            Err(err) => return Err(err),
        }
    } else {
        let login_args = login.to_login_args(&expected_did, None);
        let net = ctx.sign_in(&login_args).await?;
        let plan = net.plan_purge_pds().await?;
        (net, plan)
    };

    if plan.did != expected_did {
        bail!(
            "signed in PDS account {} does not match active keyring profile {}",
            sanitize_terminal(&plan.did),
            sanitize_terminal(&expected_did)
        );
    }

    Ok((net, plan, Some(ring)))
}

fn print_purge_plan(plan: &dern_atproto::PdsPurgePlan) {
    let count = |col: &str| plan.public_records.get(col).copied().unwrap_or(0);
    println!("PDS purge plan for {}:", sanitize_terminal(&plan.did));
    println!(
        "  Public records: {} (root: {}, rootRotation: {}, device: {}, revocation: {})",
        plan.total_public_records(),
        count(nsid::ROOT),
        count(nsid::ROOT_ROTATION),
        count(nsid::DEVICE),
        count(nsid::REVOCATION),
    );
    for (col, n) in &plan.public_records {
        if !matches!(
            col.as_str(),
            nsid::ROOT | nsid::ROOT_ROTATION | nsid::DEVICE | nsid::REVOCATION
        ) {
            println!("    other public ({}): {}", sanitize_terminal(col), n);
        }
    }
    println!("  Owned vault spaces: {}", plan.owned_vault_spaces.len());
    for space in &plan.owned_vault_spaces {
        println!("    - {}", sanitize_terminal(space));
    }
    println!("  Pairing spaces: {}", plan.pairing_spaces.len());
    for space in &plan.pairing_spaces {
        println!("    - {}", sanitize_terminal(space));
    }
    println!(
        "  Shared vault spaces (skipped; only your own records deleted): {}",
        plan.shared_vault_spaces.len()
    );
    for space in &plan.shared_vault_spaces {
        println!("    - {}", sanitize_terminal(space));
    }
    println!("  Own records in spaces: {}", plan.own_space_record_count);
}

fn verify_purge_confirmation(did: &str, confirm_arg: Option<&str>) -> Result<()> {
    verify_purge_confirmation_with(did, confirm_arg, || {
        if !std::io::stdin().is_terminal() {
            bail!(
                "refusing PDS purge in non-interactive mode without `--confirm {}`",
                sanitize_terminal(did)
            );
        }
        read_tty_purge_confirmation(did)
    })
}

fn verify_purge_confirmation_with<F>(
    did: &str,
    confirm_arg: Option<&str>,
    prompt_fn: F,
) -> Result<()>
where
    F: FnOnce() -> Result<String>,
{
    if let Some(passed) = confirm_arg {
        if passed.trim() != did {
            bail!(
                "confirmation DID {:?} does not match target account {}; pass `--confirm {}`",
                sanitize_terminal(passed),
                sanitize_terminal(did),
                sanitize_terminal(did)
            );
        }
        return Ok(());
    }

    let expected = format!("DELETE {did}");
    let typed = Zeroizing::new(prompt_fn()?);
    let line = typed.trim_end_matches(['\r', '\n']);
    if line != expected {
        bail!(
            "PDS purge aborted: confirmation text did not match `{}`",
            sanitize_terminal(&expected)
        );
    }
    Ok(())
}

fn read_tty_purge_confirmation(did: &str) -> Result<String> {
    #[cfg(unix)]
    {
        use std::io::BufRead as _;
        let mut tty = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open("/dev/tty")
            .context("opening /dev/tty for interactive purge confirmation (or pass --confirm)")?;
        let prompt = format!(
            "WARNING: This permanently deletes all Dern data for {} from the PDS.\nType `DELETE {}` to confirm: ",
            sanitize_terminal(did),
            sanitize_terminal(did),
        );
        tty.write_all(prompt.as_bytes())?;
        tty.flush()?;
        let mut reader = std::io::BufReader::new(tty);
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 {
            bail!("interactive purge confirmation aborted on EOF");
        }
        Ok(line)
    }
    #[cfg(not(unix))]
    {
        let _ = did;
        bail!("interactive /dev/tty purge confirmation requires Unix; pass --confirm <DID>")
    }
}

async fn revoke_session_best_effort(net: &AtprotoNetwork, json: bool) -> bool {
    let is_oauth = net.session().oauth_grant().await.is_some();
    match net.session().revoke().await {
        Ok(()) => is_oauth,
        Err(err) => {
            if is_oauth && !json {
                eprintln!(
                    "warning: PDS purge succeeded, but OAuth token revocation failed: {}",
                    sanitize_terminal(&err.to_string())
                );
            }
            false
        }
    }
}

async fn wipe_local_account_state(
    ctx: &Ctx,
    did: &str,
    enrolled_ring: Option<&Keyring<PassphraseProtector>>,
    json: bool,
) -> Result<LocalWipeOutcome> {
    let sock = dern_agent::socket_path_for_home(ctx.home());
    let ssh_sock = dern_agent::ssh_socket_path_for_home(ctx.home());
    let agent_alive = if let Ok(mut client) = dern_agent::AgentClient::connect(&sock).await {
        let _ = client.lock().await;
        true
    } else {
        false
    };

    let owned_ring: Option<Keyring<PassphraseProtector>>;
    let ring_opt = if let Some(r) = enrolled_ring {
        Some(r)
    } else if sealed_scheme(&ctx.keyring_path())?.is_some()
        && (ctx.is_test_mode()
            || ctx.has_cached_passphrase()
            || std::env::var_os("DERN_PASSPHRASE").is_some()
            || std::io::stdin().is_terminal())
    {
        match ctx.keyring() {
            Ok(r) => {
                owned_ring = Some(r);
                owned_ring.as_ref()
            }
            Err(err) => {
                if !json {
                    eprintln!(
                        "warning: PDS purged, but local keyring was left untouched ({})",
                        sanitize_terminal(&err.to_string())
                    );
                }
                return Ok(LocalWipeOutcome::default());
            }
        }
    } else {
        None
    };

    let mut outcome = LocalWipeOutcome::default();
    let mut should_wipe_shared_store = false;

    if let Some(ring) = ring_opt {
        let update_res = ring.update(|c| {
            c.sync_active_profile();
            let mut removed = c.remove_profile(did).is_some();
            if c.identity.as_ref().is_some_and(|i| i.did == did) {
                c.identity = None;
                c.state = DeviceState::Fresh;
                c.session = None;
                removed = true;
            }
            Ok((removed, c.profiles().len()))
        });
        match update_res {
            Ok((removed, remaining)) => {
                outcome.remaining_profiles = Some(remaining);
                outcome.local_wiped = removed;
                if remaining == 0 && removed {
                    should_wipe_shared_store = true;
                }
            }
            Err(err) if enrolled_ring.is_none() => {
                if !json {
                    eprintln!(
                        "warning: PDS purged, but local keyring could not be opened ({})",
                        sanitize_terminal(&err.to_string())
                    );
                }
                return Ok(LocalWipeOutcome::default());
            }
            Err(err) => return Err(err.into()),
        }
    } else if sealed_scheme(&ctx.keyring_path())?.is_none() {
        // Fresh/half-initialized home directory with no keyring: clean up any leftover DB/sockets.
        should_wipe_shared_store = true;
        outcome.remaining_profiles = Some(0);
    }

    if should_wipe_shared_store {
        outcome.keyring_removed = remove_file_if_present(&ctx.keyring_path())?;
        let _ = remove_file_if_present(&keyring_lock_path(&ctx.keyring_path()))?;

        let dern_db = ctx.home().join("dern.db");
        let trust_db = ctx.home().join("trust.db");
        let had_db = dern_db.exists() || trust_db.exists();
        TursoTrustStore::discard(&dern_db)?;
        TursoTrustStore::discard(&trust_db)?;
        outcome.db_removed = had_db;

        let _ = remove_file_if_present(&ctx.home().join("workspace"))?;
        if !agent_alive {
            let _ = remove_file_if_present(&sock)?;
            let _ = remove_file_if_present(&keyring_lock_path(&sock))?;
            let _ = remove_file_if_present(&ssh_sock)?;
            let _ = remove_file_if_present(&keyring_lock_path(&ssh_sock))?;
        }
        outcome.local_wiped = outcome.local_wiped || outcome.keyring_removed || outcome.db_removed;
    }

    Ok(outcome)
}

async fn purge_pds(
    ctx: &Ctx,
    login: &OptionalLoginArgs,
    dry_run: bool,
    keep_local: bool,
    confirm: Option<&str>,
) -> Result<i32> {
    let (net, plan, enrolled_ring) = resolve_purge_network(ctx, login).await?;

    if dry_run {
        if ctx.is_json() {
            print_json(&serde_json::json!({
                "did": plan.did,
                "dryRun": true,
                "totalPublicRecords": plan.total_public_records(),
                "publicRecords": plan.public_records,
                "ownedVaultSpaces": plan.owned_vault_spaces,
                "pairingSpaces": plan.pairing_spaces,
                "sharedVaultSpaces": plan.shared_vault_spaces,
                "ownSpaceRecordCount": plan.own_space_record_count,
                "plan": plan,
            }))?;
        } else {
            print_purge_plan(&plan);
            println!("Dry run: no PDS records or local state were modified.");
        }
        return Ok(0);
    }

    if !ctx.is_json() {
        print_purge_plan(&plan);
    }
    verify_purge_confirmation(&plan.did, confirm)?;

    let report = net.purge_all_dern_records().await?;
    let oauth_revoked = revoke_session_best_effort(&net, ctx.is_json()).await;
    let wipe = if keep_local {
        LocalWipeOutcome::default()
    } else {
        wipe_local_account_state(ctx, &report.did, enrolled_ring.as_ref(), ctx.is_json()).await?
    };

    if ctx.is_json() {
        print_json(&serde_json::json!({
            "did": report.did,
            "dryRun": false,
            "plan": plan,
            "report": report,
            "deletedPublicRecords": report.deleted_public_records,
            "deletedSpaceRecords": report.deleted_space_records,
            "deletedVaultSpaces": report.deleted_vault_spaces,
            "deletedPairingSpaces": report.deleted_pairing_spaces,
            "skippedSharedSpaces": report.skipped_shared_spaces,
            "oauthRevoked": oauth_revoked,
            "localWiped": wipe.local_wiped,
            "keyringRemoved": wipe.keyring_removed,
            "dbRemoved": wipe.db_removed,
            "remainingProfiles": wipe.remaining_profiles,
        }))?;
    } else {
        println!(
            "Purged PDS Dern data for {}: {} public record(s), {} space record(s), {} owned vault space(s), {} pairing space(s).",
            sanitize_terminal(&report.did),
            report.deleted_public_records,
            report.deleted_space_records,
            report.deleted_vault_spaces.len(),
            report.deleted_pairing_spaces.len(),
        );
        if !report.skipped_shared_spaces.is_empty() {
            println!(
                "  Skipped {} shared space(s) owned by other accounts (your records were deleted).",
                report.skipped_shared_spaces.len()
            );
        }
        if oauth_revoked {
            println!("  Revoked OAuth session token.");
        }
        if keep_local {
            println!("  Kept local keyring and trust store (--keep-local).");
        } else if wipe.keyring_removed || wipe.db_removed {
            println!("  Wiped local keyring and trust store; run `dern init` to start fresh.");
        } else if wipe.local_wiped
            && let Some(rem) = wipe.remaining_profiles
        {
            println!("  Removed local profile ({rem} other profile(s) remain in keyring).");
        }
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use dern_core::crypto::{MlDsaKey, Signer as _};
    use dern_store::{PassphraseProtector, TursoTrustStore};

    use crate::context::Ctx;

    #[tokio::test]
    async fn fresh_setup_preserves_db_key_between_trust_store_and_keyring() {
        let dir = tempfile::tempdir().unwrap();
        let ctx = Ctx::new(Some(dir.path().to_path_buf()));
        let protector = PassphraseProtector::new("test-passphrase-1".to_owned()).unwrap();
        let ring = dern_store::Keyring::new(ctx.keyring_path(), protector);

        let initial = ring.load().unwrap();
        let db_key = initial.db_key.clone();
        let root_vk = MlDsaKey::generate().verifying_key();
        {
            let store = ctx.store(&initial).await.unwrap();
            store
                .pin_root("did:plc:alice1234567890abcdef12", &root_vk)
                .await
                .unwrap();
        }
        ring.update(|c| {
            c.db_key = db_key;
            Ok(())
        })
        .unwrap();

        let reloaded = ring.load().unwrap();
        let reopened = TursoTrustStore::open(&dir.path().join("dern.db"), &reloaded.db_key)
            .await
            .unwrap();
        assert_eq!(
            reopened
                .pinned_root("did:plc:alice1234567890abcdef12")
                .await
                .unwrap(),
            Some(root_vk)
        );
    }

    #[tokio::test]
    #[allow(clippy::too_many_lines)] // end-to-end list, current, switch, and remove test
    async fn account_subcommands_manage_multi_account_profiles() {
        use dern_core::device::{DeviceEvent, DeviceState};
        use dern_core::fsm::StateMachine as _;
        use dern_core::keys::{DeviceKeys, DeviceKind, LocalIdentity};
        use dern_store::{AccountProfile, OAuthSession, SessionConfig};

        let dir = tempfile::tempdir().unwrap();
        let ctx = Ctx::new(Some(dir.path().to_path_buf()));
        let passphrase = "test-multi-account-pw";
        let protector = PassphraseProtector::new(passphrase.to_owned()).unwrap();
        let ring = dern_store::Keyring::new(ctx.keyring_path(), protector);

        let make_profile = |label: &str, did: &str, handle: &str| {
            let dev = DeviceKeys::generate();
            let id = LocalIdentity {
                did: did.into(),
                device: dev.clone(),
                kind: DeviceKind::Full,
                name: label.into(),
                account: None,
            };
            let state = DeviceState::Fresh
                .handle(DeviceEvent::InitAccount {
                    did: did.into(),
                    device: dev.id(),
                })
                .unwrap()
                .0;
            let session = SessionConfig {
                pds: "https://pds.example".into(),
                identifier: handle.into(),
                password: String::new(),
                plc: "https://plc.directory".into(),
                oauth: Some(OAuthSession {
                    did: did.into(),
                    pds: "https://pds.example".into(),
                    issuer: "https://pds.example".into(),
                    token_endpoint: "https://pds.example/oauth/token".into(),
                    revocation_endpoint: None,
                    client_id: "http://localhost".into(),
                    dpop_key: "dpop".into(),
                    refresh_token: format!("rt-{label}"),
                    access_token: None,
                    expires_at: None,
                }),
            };
            AccountProfile::new(label, did, Some(id), state, Some(session))
        };

        let mut contents = ring.load().unwrap();
        contents
            .add_profile(make_profile(
                "Personal",
                "did:plc:aliceaaaaaaaaaaaaaaaaaaa",
                "alice.test",
            ))
            .unwrap();
        contents
            .add_profile(make_profile(
                "Work",
                "did:plc:bobbbbbbbbbbbbbbbbbbbbbb",
                "bob.test",
            ))
            .unwrap();
        ring.save(&contents).unwrap();

        let authed_ctx = Ctx::new(Some(dir.path().to_path_buf()));
        let _ = authed_ctx
            .keyring_with_passphrase(zeroize::Zeroizing::new(passphrase.to_owned()))
            .unwrap();
        // Verify resolve_profile_did & run_account paths via explicit keyring helper:
        let test_ctx = Ctx::with_test_passphrase(dir.path().to_path_buf(), passphrase);
        assert_eq!(
            super::run_account(&test_ctx, super::AccountCommand::List)
                .await
                .unwrap(),
            0
        );
        assert_eq!(
            super::run_account(&test_ctx, super::AccountCommand::Current)
                .await
                .unwrap(),
            0
        );
        assert_eq!(
            super::run_account(
                &test_ctx,
                super::AccountCommand::Switch {
                    did: "did:plc:bobbbbbbbbbbbbbbbbbbbbbb".into(),
                }
            )
            .await
            .unwrap(),
            0
        );
        let after_switch = test_ctx.keyring().unwrap().load().unwrap();
        assert_eq!(
            after_switch.active_did.as_deref(),
            Some("did:plc:bobbbbbbbbbbbbbbbbbbbbbb")
        );
        assert_eq!(
            after_switch.identity.as_ref().unwrap().did,
            "did:plc:bobbbbbbbbbbbbbbbbbbbbbb"
        );

        assert_eq!(
            super::run_account(
                &test_ctx,
                super::AccountCommand::Remove {
                    did: "did:plc:bobbbbbbbbbbbbbbbbbbbbbb".into(),
                }
            )
            .await
            .unwrap(),
            0
        );
        let after_remove = test_ctx.keyring().unwrap().load().unwrap();
        assert_eq!(
            after_remove.active_did.as_deref(),
            Some("did:plc:aliceaaaaaaaaaaaaaaaaaaa")
        );
        assert_eq!(after_remove.profiles().len(), 1);
    }

    #[test]
    fn purge_confirmation_enforces_exact_did_or_delete_phrase() {
        let did = "did:plc:aliceaaaaaaaaaaaaaaaaaaa";
        assert!(super::verify_purge_confirmation_with(did, Some(did), || unreachable!()).is_ok());
        assert!(
            super::verify_purge_confirmation_with(
                did,
                Some("did:plc:wrongaaaaaaaaaaaaaaaaaaa"),
                || { unreachable!() }
            )
            .is_err()
        );
        assert!(
            super::verify_purge_confirmation_with(did, None, || Ok(format!("DELETE {did}\n")))
                .is_ok()
        );
        for bad in [
            format!("delete {did}\n"),
            format!("{did}\n"),
            format!(" DELETE {did}\n"),
            String::new(),
            "DELETE did:plc:wrong\n".to_owned(),
        ] {
            assert!(
                super::verify_purge_confirmation_with(did, None, || Ok(bad.clone())).is_err(),
                "expected {bad:?} to fail"
            );
        }
        // In test context without `--confirm`, non-interactive stdin refuses cleanly.
        assert!(super::verify_purge_confirmation(did, None).is_err());
    }

    #[derive(Default)]
    struct MockAccountPurgePds {
        public_records: std::collections::BTreeMap<String, Vec<String>>,
        spaces: std::collections::BTreeMap<String, Vec<(String, String)>>,
        deleted_spaces: Vec<String>,
        oauth_revoked: bool,
        session_revoked: bool,
    }

    impl MockAccountPurgePds {
        fn seeded(did_a: &str, did_b: &str) -> Self {
            let mut st = Self::default();
            st.public_records
                .insert(dern_core::nsid::ROOT.into(), vec!["self".into()]);
            st.public_records
                .insert(dern_core::nsid::ROOT_ROTATION.into(), vec!["r1".into()]);
            st.public_records
                .insert(dern_core::nsid::DEVICE.into(), vec!["dev1".into()]);
            st.public_records
                .insert(dern_core::nsid::REVOCATION.into(), vec!["rev1".into()]);

            let personal = format!(
                "at:space/{did_a}/{}/{}",
                dern_core::nsid::VAULT_SPACE,
                dern_core::engine::PERSONAL_SKEY
            );
            let team_bob = format!("at:space/{did_b}/{}/team-bob", dern_core::nsid::VAULT_SPACE);
            let pairing = format!("at:space/{did_a}/{}/sess-1", dern_core::nsid::PAIRING_SPACE);
            st.spaces.insert(
                personal,
                vec![
                    (dern_core::nsid::META.into(), "s000000000000".into()),
                    (dern_core::nsid::ITEM.into(), "item1".into()),
                ],
            );
            st.spaces.insert(
                team_bob,
                vec![(dern_core::nsid::ENVELOPE.into(), "env-a".into())],
            );
            st.spaces.insert(
                pairing,
                vec![(dern_core::nsid::PAIRING_MESSAGE.into(), "dev1-0".into())],
            );
            st
        }
    }

    async fn read_mock_http_request(s: &mut tokio::net::TcpStream) -> Option<(String, Vec<u8>)> {
        use tokio::io::AsyncReadExt as _;
        let mut buf = Vec::new();
        let mut tmp = [0u8; 4096];
        let header_end = loop {
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break pos;
            }
            let n = s.read(&mut tmp).await.ok()?;
            if n == 0 {
                return None;
            }
            buf.extend_from_slice(&tmp[..n]);
        };
        let head = String::from_utf8_lossy(&buf[..header_end]).into_owned();
        let content_len = head
            .lines()
            .find_map(|line| {
                let (k, v) = line.split_once(':')?;
                k.trim()
                    .eq_ignore_ascii_case("content-length")
                    .then(|| v.trim().parse::<usize>().ok())
                    .flatten()
            })
            .unwrap_or(0);
        let body_start = header_end + 4;
        while buf.len() < body_start + content_len {
            let n = s.read(&mut tmp).await.ok()?;
            if n == 0 {
                break;
            }
            buf.extend_from_slice(&tmp[..n]);
        }
        let body = buf[body_start..body_start + content_len.min(buf.len() - body_start)].to_vec();
        Some((head, body))
    }

    #[allow(clippy::too_many_lines)] // mock ATProto PDS HTTP router covering public records, spaces, and OAuth/session revocation
    async fn spawn_mock_pds(
        did_a: &'static str,
        state: std::sync::Arc<tokio::sync::Mutex<MockAccountPurgePds>>,
    ) -> String {
        use tokio::io::AsyncWriteExt as _;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let base_url = format!("http://127.0.0.1:{port}");
        let base_clone = base_url.clone();
        tokio::spawn(async move {
            loop {
                let Ok((mut s, _)) = listener.accept().await else {
                    break;
                };
                let st = std::sync::Arc::clone(&state);
                let pds_url = base_clone.clone();
                tokio::spawn(async move {
                    let Some((head, body)) = read_mock_http_request(&mut s).await else {
                        return;
                    };
                    let target = head
                        .lines()
                        .next()
                        .and_then(|l| l.split_whitespace().nth(1))
                        .unwrap_or("/");
                    let (path, query) = target.split_once('?').unwrap_or((target, ""));
                    let params: std::collections::HashMap<String, String> =
                        url::form_urlencoded::parse(query.as_bytes())
                            .into_owned()
                            .collect();
                    let mut guard = st.lock().await;
                    let (status, resp_body) = match path {
                        p if p == format!("/{did_a}") => (
                            200,
                            serde_json::json!({
                                "id": did_a,
                                "alsoKnownAs": ["at://alice.test"],
                                "service": [{
                                    "id": "#atproto_pds",
                                    "type": "AtprotoPersonalDataServer",
                                    "serviceEndpoint": pds_url,
                                }],
                            })
                            .to_string(),
                        ),
                        "/xrpc/com.atproto.identity.resolveHandle" => {
                            (200, serde_json::json!({ "did": did_a }).to_string())
                        }
                        "/xrpc/com.atproto.server.createSession" => (
                            200,
                            serde_json::json!({
                                "did": did_a,
                                "accessJwt": "at-test",
                                "refreshJwt": "rt-test",
                            })
                            .to_string(),
                        ),
                        "/xrpc/com.atproto.server.deleteSession" => {
                            guard.session_revoked = true;
                            (200, "{}".to_owned())
                        }
                        "/oauth/revoke" => {
                            guard.oauth_revoked = true;
                            (200, "{}".to_owned())
                        }
                        "/xrpc/com.atproto.repo.listRecords" => {
                            let col = params.get("collection").map_or("", String::as_str);
                            let recs: Vec<serde_json::Value> = guard
                                .public_records
                                .get(col)
                                .into_iter()
                                .flatten()
                                .map(|rk| {
                                    serde_json::json!({
                                        "uri": format!("at://{did_a}/{col}/{rk}"),
                                        "value": {},
                                    })
                                })
                                .collect();
                            (200, serde_json::json!({ "records": recs }).to_string())
                        }
                        "/xrpc/com.atproto.repo.deleteRecord" => {
                            let req: serde_json::Value = serde_json::from_slice(&body).unwrap();
                            let col = req["collection"].as_str().unwrap_or_default();
                            let rk = req["rkey"].as_str().unwrap_or_default();
                            if let Some(vec) = guard.public_records.get_mut(col) {
                                vec.retain(|x| x != rk);
                            }
                            (200, "{}".to_owned())
                        }
                        "/xrpc/com.atproto.space.listSpaces" => {
                            let ty = params.get("spaceType").map_or("", String::as_str);
                            let spaces: Vec<serde_json::Value> = guard
                                .spaces
                                .keys()
                                .filter(|s| s.contains(&format!("/{ty}/")))
                                .map(|s| serde_json::json!({ "space": s }))
                                .collect();
                            (200, serde_json::json!({ "spaces": spaces }).to_string())
                        }
                        "/xrpc/com.atproto.space.listRecords" => {
                            let space = params.get("space").map_or("", String::as_str);
                            let recs: Vec<serde_json::Value> = guard
                                .spaces
                                .get(space)
                                .into_iter()
                                .flatten()
                                .map(|(c, r)| {
                                    serde_json::json!({ "collection": c, "rkey": r, "value": {} })
                                })
                                .collect();
                            (200, serde_json::json!({ "records": recs }).to_string())
                        }
                        "/xrpc/com.atproto.space.deleteRecord" => {
                            let req: serde_json::Value = serde_json::from_slice(&body).unwrap();
                            let space = req["space"].as_str().unwrap_or_default();
                            let col = req["collection"].as_str().unwrap_or_default();
                            let rk = req["rkey"].as_str().unwrap_or_default();
                            if let Some(vec) = guard.spaces.get_mut(space) {
                                vec.retain(|(c, r)| !(c == col && r == rk));
                            }
                            (200, "{}".to_owned())
                        }
                        "/xrpc/com.atproto.space.deleteSpace" => {
                            let req: serde_json::Value = serde_json::from_slice(&body).unwrap();
                            let space = req["space"].as_str().unwrap_or_default().to_owned();
                            if guard.spaces.remove(&space).is_some() {
                                guard.deleted_spaces.push(space);
                            }
                            (200, "{}".to_owned())
                        }
                        _ => (404, serde_json::json!({ "error": "NotFound" }).to_string()),
                    };
                    let reason = if status == 200 { "OK" } else { "Not Found" };
                    let resp = format!(
                        "HTTP/1.1 {status} {reason}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                        resp_body.len(),
                        resp_body
                    );
                    let _ = s.write_all(resp.as_bytes()).await;
                });
            }
        });
        base_url
    }

    fn seed_enrolled_profile(
        dir: &std::path::Path,
        passphrase: &str,
        did: &str,
        pds_url: &str,
        use_oauth: bool,
    ) -> (
        dern_store::Keyring<PassphraseProtector>,
        dern_store::KeyringContents,
    ) {
        use dern_core::device::{DeviceEvent, DeviceState};
        use dern_core::fsm::StateMachine as _;
        use dern_core::keys::{DeviceKeys, DeviceKind, LocalIdentity};
        use dern_store::{AccountProfile, KeyringContents, OAuthSession, SessionConfig};

        let protector = PassphraseProtector::new(passphrase.to_owned()).unwrap();
        let ring = dern_store::Keyring::new(dir.join("keyring.json"), protector);
        let dev = DeviceKeys::generate();
        let id = LocalIdentity {
            did: did.into(),
            device: dev.clone(),
            kind: DeviceKind::Full,
            name: "cli".into(),
            account: None,
        };
        let state = DeviceState::Fresh
            .handle(DeviceEvent::InitAccount {
                did: did.into(),
                device: dev.id(),
            })
            .unwrap()
            .0;
        let oauth = use_oauth.then(|| OAuthSession {
            did: did.into(),
            pds: pds_url.into(),
            issuer: pds_url.into(),
            token_endpoint: format!("{pds_url}/oauth/token"),
            revocation_endpoint: Some(format!("{pds_url}/oauth/revoke")),
            client_id: "http://localhost".into(),
            // Valid non-zero 32-byte P-256 scalar in base64url.
            dpop_key: "AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE".into(),
            refresh_token: "rt-live".into(),
            access_token: Some("at-live".into()),
            expires_at: Some(dern_core::ports::Clock::now(&dern_core::ports::SystemClock) + 3600),
        });
        let sess = SessionConfig {
            pds: pds_url.into(),
            identifier: "alice.test".into(),
            password: if use_oauth {
                String::new()
            } else {
                "pw".into()
            },
            plc: pds_url.into(),
            oauth,
        };
        let mut contents = KeyringContents::fresh();
        contents
            .add_profile(AccountProfile::new(
                "Personal",
                did,
                Some(id),
                state,
                Some(sess),
            ))
            .unwrap();
        ring.save(&contents).unwrap();
        (ring, contents)
    }

    #[tokio::test]
    async fn purge_pds_dry_run_and_confirmation_guards() {
        const DID_A: &str = "did:plc:aliceaaaaaaaaaaaaaaaaaaa";
        const DID_B: &str = "did:plc:bobbbbbbbbbbbbbbbbbbbbbb";

        let state = std::sync::Arc::new(tokio::sync::Mutex::new(MockAccountPurgePds::seeded(
            DID_A, DID_B,
        )));
        let pds_url = spawn_mock_pds(DID_A, std::sync::Arc::clone(&state)).await;

        let dir = tempfile::tempdir().unwrap();
        let pass = "purge-dry-pw";
        let (_ring, contents) = seed_enrolled_profile(dir.path(), pass, DID_A, &pds_url, true);
        let ctx = Ctx::with_test_passphrase(dir.path().to_path_buf(), pass).with_json(true);
        let _store = ctx.store(&contents).await.unwrap();

        assert_eq!(
            super::run_account(
                &ctx,
                super::AccountCommand::PurgePds {
                    login: crate::OptionalLoginArgs::default(),
                    dry_run: true,
                    keep_local: false,
                    confirm: None,
                },
            )
            .await
            .unwrap(),
            0
        );
        assert!(ctx.keyring_path().exists());
        assert!(dir.path().join("dern.db").exists());
        assert_eq!(state.lock().await.spaces.len(), 3);

        assert!(
            super::run_account(
                &ctx,
                super::AccountCommand::PurgePds {
                    login: crate::OptionalLoginArgs::default(),
                    dry_run: false,
                    keep_local: false,
                    confirm: Some(DID_B.into()),
                },
            )
            .await
            .is_err()
        );
        assert!(
            super::run_account(
                &ctx,
                super::AccountCommand::PurgePds {
                    login: crate::OptionalLoginArgs::default(),
                    dry_run: false,
                    keep_local: false,
                    confirm: None,
                },
            )
            .await
            .is_err()
        );
        assert_eq!(state.lock().await.spaces.len(), 3);
    }

    #[tokio::test]
    async fn purge_pds_keep_local_and_wipe_with_oauth_revocation() {
        const DID_A: &str = "did:plc:aliceaaaaaaaaaaaaaaaaaaa";
        const DID_B: &str = "did:plc:bobbbbbbbbbbbbbbbbbbbbbb";

        let state = std::sync::Arc::new(tokio::sync::Mutex::new(MockAccountPurgePds::seeded(
            DID_A, DID_B,
        )));
        let pds_url = spawn_mock_pds(DID_A, std::sync::Arc::clone(&state)).await;

        let dir = tempfile::tempdir().unwrap();
        let pass = "purge-wipe-pw";
        let (_ring, contents) = seed_enrolled_profile(dir.path(), pass, DID_A, &pds_url, true);
        let ctx = Ctx::with_test_passphrase(dir.path().to_path_buf(), pass).with_json(true);
        let _store = ctx.store(&contents).await.unwrap();
        std::fs::write(dir.path().join("workspace"), b"/tmp/old-ws").unwrap();
        std::fs::write(dir.path().join("agent.sock"), b"").unwrap();
        std::fs::write(dir.path().join("ssh-agent.sock"), b"").unwrap();

        // `--keep-local` purges PDS and revokes OAuth, while preserving local state.
        assert_eq!(
            super::run_account(
                &ctx,
                super::AccountCommand::PurgePds {
                    login: crate::OptionalLoginArgs::default(),
                    dry_run: false,
                    keep_local: true,
                    confirm: Some(DID_A.into()),
                },
            )
            .await
            .unwrap(),
            0
        );
        {
            let st = state.lock().await;
            assert!(st.public_records.values().all(Vec::is_empty));
            assert_eq!(st.deleted_spaces.len(), 2);
            assert!(st.spaces.values().all(Vec::is_empty));
            assert!(st.oauth_revoked);
        }
        assert!(ctx.keyring_path().exists());
        assert!(dir.path().join("dern.db").exists());

        // Re-seed PDS and purge without `--keep-local`: wipes keyring, DB, workspace, and stale sockets.
        *state.lock().await = MockAccountPurgePds::seeded(DID_A, DID_B);
        assert_eq!(
            super::run_account(
                &ctx,
                super::AccountCommand::PurgePds {
                    login: crate::OptionalLoginArgs::default(),
                    dry_run: false,
                    keep_local: false,
                    confirm: Some(DID_A.into()),
                },
            )
            .await
            .unwrap(),
            0
        );
        assert!(
            dern_store::sealed_scheme(&ctx.keyring_path())
                .unwrap()
                .is_none()
        );
        assert!(!dir.path().join("dern.db").exists());
        assert!(!dir.path().join("dern.db-wal").exists());
        assert!(!dir.path().join("dern.db-shm").exists());
        assert!(!dir.path().join("workspace").exists());
        assert!(!dir.path().join("agent.sock").exists());
        assert!(!dir.path().join("ssh-agent.sock").exists());
        assert!(state.lock().await.oauth_revoked);

        // Clean slate is immediately ready for fresh `init` setup.
        let fresh_ring = ctx.keyring().unwrap();
        let fresh_contents = fresh_ring.load().unwrap();
        assert!(fresh_contents.profiles().is_empty());
        let fresh_store = ctx.store(&fresh_contents).await.unwrap();
        assert!(fresh_store.pinned_root(DID_A).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn purge_pds_multi_profile_and_fresh_device_mode() {
        const DID_A: &str = "did:plc:aliceaaaaaaaaaaaaaaaaaaa";
        const DID_B: &str = "did:plc:bobbbbbbbbbbbbbbbbbbbbbb";

        let state = std::sync::Arc::new(tokio::sync::Mutex::new(MockAccountPurgePds::seeded(
            DID_A, DID_B,
        )));
        let pds_url = spawn_mock_pds(DID_A, std::sync::Arc::clone(&state)).await;

        let pass = "purge-multi-pw";
        let multi_dir = tempfile::tempdir().unwrap();
        let (multi_ring, mut multi_contents) =
            seed_enrolled_profile(multi_dir.path(), pass, DID_A, &pds_url, false);
        let bob_dev = dern_core::keys::DeviceKeys::generate();
        let bob_state = <dern_core::device::DeviceState as dern_core::fsm::StateMachine>::handle(
            dern_core::device::DeviceState::Fresh,
            dern_core::device::DeviceEvent::InitAccount {
                did: DID_B.into(),
                device: bob_dev.id(),
            },
        )
        .unwrap()
        .0;
        multi_contents
            .add_profile(dern_store::AccountProfile::new(
                "Work",
                DID_B,
                Some(dern_core::keys::LocalIdentity {
                    did: DID_B.into(),
                    device: bob_dev,
                    kind: dern_core::keys::DeviceKind::Full,
                    name: "cli".into(),
                    account: None,
                }),
                bob_state,
                None,
            ))
            .unwrap();
        multi_ring.save(&multi_contents).unwrap();
        let multi_ctx = Ctx::with_test_passphrase(multi_dir.path().to_path_buf(), pass);
        let _ = multi_ctx.store(&multi_contents).await.unwrap();
        assert_eq!(
            super::run_account(
                &multi_ctx,
                super::AccountCommand::PurgePds {
                    login: crate::OptionalLoginArgs::default(),
                    dry_run: false,
                    keep_local: false,
                    confirm: Some(DID_A.into()),
                },
            )
            .await
            .unwrap(),
            0
        );
        assert!(multi_ctx.keyring_path().exists());
        assert!(multi_dir.path().join("dern.db").exists());
        let remaining = multi_ring.load().unwrap();
        assert_eq!(remaining.profiles().len(), 1);
        assert_eq!(remaining.active_did.as_deref(), Some(DID_B));

        // Fresh/wiped device mode (`--handle` with no local keyring): purges directly via PDS sign-in.
        let fresh_home = tempfile::tempdir().unwrap();
        let fresh_ctx = Ctx::new(Some(fresh_home.path().to_path_buf()));
        *state.lock().await = MockAccountPurgePds::seeded(DID_A, DID_B);
        assert_eq!(
            super::run_account(
                &fresh_ctx,
                super::AccountCommand::PurgePds {
                    login: crate::OptionalLoginArgs {
                        handle: Some("alice.test".into()),
                        pds: Some(pds_url.clone()),
                        password: Some("pw".into()),
                        plc: Some(pds_url),
                    },
                    dry_run: false,
                    keep_local: false,
                    confirm: Some(DID_A.into()),
                },
            )
            .await
            .unwrap(),
            0
        );
        let st_after = state.lock().await;
        assert!(st_after.public_records.values().all(Vec::is_empty));
        assert_eq!(st_after.deleted_spaces.len(), 2);
        assert!(st_after.session_revoked);
    }
}
