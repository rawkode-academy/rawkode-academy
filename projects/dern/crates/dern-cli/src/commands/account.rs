//! `dern init`, `dern recover`, `dern login`, `dern passwd`, `dern anchor`, `dern kit` and `dern account`.

use std::io::IsTerminal as _;
use std::path::Path;

use anyhow::{Context as _, Result, bail};
use clap::Subcommand;
use dern_core::device::{DeviceEvent, DeviceState};
use dern_core::engine::{Engine, PERSONAL_SKEY};
use dern_core::fsm::StateMachine as _;
use dern_core::nsid;
use dern_core::ports::{Publisher as _, SystemClock};
use dern_core::recovery::RecoveryKit;
use dern_core::vault::VaultRef;
use dern_cue::core_types;
use dern_store::{
    AccountProfile, KeyringContents, PassphraseProtector, SessionConfig, sealed_scheme,
};
use zeroize::Zeroizing;

use crate::LoginArgs;
use crate::commands::config::report_pull;
use crate::context::{
    self, Ctx, DernEngine, format_fingerprint, print_json, sanitize_terminal, wire,
};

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
#[allow(clippy::too_many_lines)] // flat subcommand dispatcher across four account commands
pub async fn run_account(ctx: &Ctx, cmd: AccountCommand) -> Result<i32> {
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
        }
    }
    let ring = ctx.keyring()?;
    match cmd {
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

#[cfg(test)]
mod tests {
    use dern_core::crypto::{MlDsaKey, Signer as _};
    use dern_core::ports::TrustStore as _;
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
}
