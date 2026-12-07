//! `kist init`, `kist recover` and `kist anchor`.

use anyhow::{Result, bail};
use kist_core::device::DeviceEvent;
use kist_core::engine::Engine;
use kist_core::fsm::StateMachine as _;
use kist_core::ports::SystemClock;
use kist_core::recovery::RecoveryKit;
use kist_store::SessionConfig;

use crate::LoginArgs;
use crate::context::Ctx;

/// Creates account keys and sets up this device.
pub async fn init(ctx: &Ctx, login: &LoginArgs, device_name: &str) -> Result<i32> {
    let ring = ctx.keyring()?;
    let mut contents = ring.load()?;
    if contents.identity.is_some() {
        bail!("this device is already set up ({})", ring.path().display());
    }
    let session = SessionConfig::from(login);
    let net = ctx.network(&session).await?;
    let store = ctx.store(&contents).await?;
    let (engine, kit) = Engine::init_account(net, store, SystemClock, device_name).await?;

    let me = engine.identity();
    let (state, _) = contents.state.handle(DeviceEvent::InitAccount {
        did: me.did.clone(),
        device: me.device.id(),
    })?;
    contents.state = state;
    contents.identity = Some(me.clone());
    contents.session = Some(session);
    ring.save(&contents)?;

    println!("Kist is set up for {}.", me.did);
    println!("Device: {} ({})", device_name, me.device.id());
    println!("Trust anchor: {}", engine.trust_anchor().await?);
    println!();
    println!("Recovery kit (write it down; it is shown once):");
    println!("  {}", kit.display().as_str());
    Ok(0)
}

/// Restores access from a recovery kit.
pub async fn recover(ctx: &Ctx, login: &LoginArgs, kit: &str, device_name: &str) -> Result<i32> {
    let ring = ctx.keyring()?;
    let mut contents = ring.load()?;
    if contents.identity.is_some() {
        bail!("this device is already set up ({})", ring.path().display());
    }
    let kit = RecoveryKit::parse(kit)?;
    let session = SessionConfig::from(login);
    let net = ctx.network(&session).await?;
    let store = ctx.store(&contents).await?;
    let engine = Engine::recover(net, store, SystemClock, &kit, device_name).await?;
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
    println!("Revoke lost devices with `kist device revoke <id>`.");
    Ok(0)
}

/// Prints the trust anchor.
pub async fn anchor(ctx: &Ctx) -> Result<i32> {
    let (engine, _) = ctx.engine().await?;
    println!("{}", engine.trust_anchor().await?);
    Ok(0)
}
