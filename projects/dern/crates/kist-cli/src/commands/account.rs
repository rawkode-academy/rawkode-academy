//! `kist init`, `kist recover` and `kist anchor`.

use std::path::Path;

use anyhow::{Result, bail};
use kist_core::device::DeviceEvent;
use kist_core::engine::{Engine, PERSONAL_SKEY};
use kist_core::fsm::StateMachine as _;
use kist_core::nsid;
use kist_core::ports::SystemClock;
use kist_core::vault::VaultRef;
use kist_cue::core_types;
use kist_store::SessionConfig;

use crate::LoginArgs;
use crate::commands::config::report_pull;
use crate::context::{self, Ctx, KistEngine, wire};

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

async fn pull_into(ctx: &Ctx, engine: &KistEngine, dir: &Path) -> Result<()> {
    let ws = ctx.workspace(Some(dir))?;
    let outcomes = ws.pull(engine, false).await?;
    ctx.set_workspace(dir)?;
    report_pull(&outcomes);
    println!("Working copy: {}", ws.root().display());
    Ok(())
}

/// Creates account keys, sets up this device and the working copy.
pub async fn init(
    ctx: &Ctx,
    login: &LoginArgs,
    device_name: &str,
    dir: &Path,
    core_types_arg: &str,
) -> Result<i32> {
    let types = selected_types(core_types_arg)?;
    let ring = ctx.keyring()?;
    let mut contents = ring.load()?;
    if contents.identity.is_some() {
        bail!("this device is already set up ({})", ring.path().display());
    }
    let session = SessionConfig::from(login);
    let net = ctx.network(&session).await?;
    let store = ctx.store(&contents).await?;
    let (engine, kit) = Engine::init_account(net, store, SystemClock, device_name).await?;
    let engine = wire(engine);

    let me = engine.identity();
    let (state, _) = contents.state.handle(DeviceEvent::InitAccount {
        did: me.did.clone(),
        device: me.device.id(),
    })?;
    contents.state = state;
    contents.identity = Some(me.clone());
    contents.session = Some(session);
    ring.save(&contents)?;

    // Shown before anything else can fail: it cannot be shown again.
    println!("Recovery kit. Write it down and keep it offline: it is shown once,");
    println!("and you need it to add devices, revoke devices and recover.");
    println!("  {}", kit.display().as_str());
    println!();
    drop(kit);

    let module = core_types::module_with(&types).expect("validated above");
    engine.put_config(&personal(&me.did)?, module, None).await?;

    println!("Kist is set up for {}.", me.did);
    println!("Device: {} ({})", device_name, me.device.id());
    println!("Trust anchor: {}", engine.trust_anchor().await?);
    pull_into(ctx, &engine, dir).await?;
    Ok(0)
}

/// Sets up this device from a recovery kit.
pub async fn recover(ctx: &Ctx, login: &LoginArgs, device_name: &str, dir: &Path) -> Result<i32> {
    let ring = ctx.keyring()?;
    let mut contents = ring.load()?;
    if contents.identity.is_some() {
        bail!("this device is already set up ({})", ring.path().display());
    }
    let kit = context::recovery_kit()?;
    let session = SessionConfig::from(login);
    let net = ctx.network(&session).await?;
    let store = ctx.store(&contents).await?;
    let (engine, failed) = Engine::recover(net, store, SystemClock, &kit, device_name).await?;
    drop(kit);
    let engine = wire(engine);
    let me = engine.identity();
    let (state, _) = contents.state.handle(DeviceEvent::InitAccount {
        did: me.did.clone(),
        device: me.device.id(),
    })?;
    contents.state = state;
    contents.identity = Some(me.clone());
    contents.session = Some(session);
    ring.save(&contents)?;
    println!("Recovered {} on new device {}.", me.did, me.device.id());
    for (vault, why) in &failed {
        eprintln!("warning: could not open {vault}: {why}");
    }
    pull_into(ctx, &engine, dir).await?;
    println!("Revoke lost devices with `kist device revoke <id>`.");
    Ok(0)
}

/// Prints the trust anchor.
pub async fn anchor(ctx: &Ctx) -> Result<i32> {
    let (engine, _) = ctx.engine().await?;
    println!("{}", engine.trust_anchor().await?);
    Ok(0)
}
