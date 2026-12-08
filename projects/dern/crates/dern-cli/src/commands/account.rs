//! `dern init`, `dern recover`, `dern login`, `dern passwd`, `dern anchor` and `dern kit`.

use std::io::IsTerminal as _;
use std::path::Path;

use anyhow::{Context as _, Result, bail};
use dern_core::device::DeviceEvent;
use dern_core::engine::{Engine, PERSONAL_SKEY};
use dern_core::fsm::StateMachine as _;
use dern_core::nsid;
use dern_core::ports::SystemClock;
use dern_core::recovery::RecoveryKit;
use dern_core::vault::VaultRef;
use dern_cue::core_types;
use dern_store::{PassphraseProtector, sealed_scheme};
use zeroize::Zeroizing;

use crate::LoginArgs;
use crate::commands::config::report_pull;
use crate::context::{self, Ctx, DernEngine, format_fingerprint, sanitize_terminal, wire};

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
fn show_and_confirm_kit(kit: &RecoveryKit) -> Result<()> {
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
/// has confirmed the recovery kit.
pub async fn init(
    ctx: &Ctx,
    login: &LoginArgs,
    device_name: &str,
    dir: &Path,
    core_types_arg: &str,
) -> Result<i32> {
    let types = selected_types(core_types_arg)?;
    let ring = ctx.setup_keyring()?;
    let contents = ring.load()?;
    if contents.identity.is_some() {
        bail!("this device is already set up ({})", ring.path().display());
    }
    ctx.discard_store()?;
    let net = ctx.sign_in(login).await?;
    DernEngine::ensure_new_account(&net).await?;

    let kit = RecoveryKit::generate();
    show_and_confirm_kit(&kit)?;
    let store = ctx.store(&contents).await?;
    let engine = Engine::init_account_with_kit(net, store, SystemClock, &kit, device_name).await?;
    drop(kit);
    let engine = wire(engine);

    let me = engine.identity().clone();
    let session = Ctx::session_config(engine.network(), login).await;
    ring.update(|c| {
        if c.identity.is_some() {
            return Err(dern_core::Error::Protocol(
                "this device is already set up".into(),
            ));
        }
        let (state, _) = c.state.clone().handle(DeviceEvent::InitAccount {
            did: me.did.clone(),
            device: me.device.id(),
        })?;
        c.state = state;
        c.identity = Some(me.clone());
        c.session = Some(session);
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

/// Sets up this device from a recovery kit.
pub async fn recover(ctx: &Ctx, login: &LoginArgs, device_name: &str, dir: &Path) -> Result<i32> {
    let ring = ctx.setup_keyring()?;
    let contents = ring.load()?;
    if contents.identity.is_some() {
        bail!("this device is already set up ({})", ring.path().display());
    }
    ctx.discard_store()?;
    let kit = context::recovery_kit()?;
    let net = ctx.sign_in(login).await?;
    let store = ctx.store(&contents).await?;
    let (engine, failed) = Engine::recover(net, store, SystemClock, &kit, device_name).await?;
    drop(kit);
    let engine = wire(engine);
    let me = engine.identity().clone();
    let session = Ctx::session_config(engine.network(), login).await;
    ring.update(|c| {
        if c.identity.is_some() {
            return Err(dern_core::Error::Protocol(
                "this device is already set up".into(),
            ));
        }
        let (state, _) = c.state.clone().handle(DeviceEvent::InitAccount {
            did: me.did.clone(),
            device: me.device.id(),
        })?;
        c.state = state;
        c.identity = Some(me.clone());
        c.session = Some(session);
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
    let contents = ring.load()?;
    let Some(identity) = contents.identity.clone() else {
        bail!("this device is not set up; use `dern init`, `dern recover` or `dern device join`");
    };
    let net = ctx.sign_in(login).await?;
    if net.session().did() != identity.did {
        bail!(
            "signed in as {}, but this device belongs to {}",
            sanitize_terminal(net.session().did()),
            sanitize_terminal(&identity.did)
        );
    }
    let session = Ctx::session_config(&net, login).await;
    ring.update(|c| {
        c.session = Some(session);
        Ok(())
    })?;
    println!(
        "Signed in as {} on {}.",
        sanitize_terminal(&identity.did),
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

/// Prints the trust anchor.
pub async fn anchor(ctx: &Ctx) -> Result<i32> {
    let (engine, _) = ctx.engine().await?;
    let anchor = engine.trust_anchor().await?;
    println!("{anchor}");
    if std::io::stderr().is_terminal() {
        eprintln!("Fingerprint: {}", format_fingerprint(&anchor.fingerprint));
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
