//! `dern device ...`: pairing, listing and revoking devices.

use std::io::Write as _;

use anyhow::{Context as _, Result, bail};
use async_trait::async_trait;
use clap::{Subcommand, ValueEnum};
use dern_core::crypto::VerifyingKey;
use dern_core::device::DeviceEvent;
use dern_core::fsm::StateMachine as _;
use dern_core::keys::{DeviceId, DeviceKeys, DeviceKind, DevicePublic, LocalIdentity};
use dern_core::pairing::{
    Certifier, Joiner, JoinerContext, PendingDevice, Sponsor, SponsorContext,
};
use dern_core::ports::{Clock as _, Publisher as _, SystemClock, TrustStore as _};
use dern_core::records::{DeviceRecord, RootRecord};
use dern_p2p::{
    JoinerHooks, JoinerListener, PairingTicket, RelayChoice, SponsorHooks, connect_to_joiner,
    drive_joiner, drive_sponsor,
};
use dern_store::{KeyringContents, TursoTrustStore};

use crate::LoginArgs;
use crate::context::{self, Ctx, DernEngine};

/// Kind of device to enroll.
#[derive(Clone, Copy, ValueEnum)]
pub enum Kind {
    /// A device a person uses: reads and writes vaults, pairs others.
    Full,
    /// A workload: reads vaults, cannot pair devices or issue bundles.
    Machine,
}

/// Device subcommands.
#[derive(Subcommand)]
pub enum DeviceCommand {
    /// On a NEW device: show a pairing ticket and wait to be enrolled.
    Join {
        #[command(flatten)]
        login: LoginArgs,
        /// Name of this device.
        #[arg(long, default_value = "cli")]
        name: String,
        /// Kind of device.
        #[arg(long, value_enum, default_value = "full")]
        kind: Kind,
        /// Connect directly on this machine or LAN, without n0's relays.
        #[arg(long)]
        local: bool,
    },
    /// On an ENROLLED device: enroll the device that showed a ticket. This
    /// device vouches for it, so no recovery kit is needed; revoking this
    /// device later also revokes the new one.
    Add {
        /// The `dernpair:` ticket the new device printed, or `-` to read it
        /// from stdin (keeps it out of shell history).
        ticket: String,
        /// Certify with the root key from the recovery kit instead, so the
        /// new device does not depend on this one.
        #[arg(long)]
        kit: bool,
        /// Approve a machine without asking. People's devices are always
        /// confirmed by comparing the pairing code.
        #[arg(long)]
        yes: bool,
        /// Connect directly on this machine or LAN, without n0's relays.
        #[arg(long)]
        local: bool,
    },
    /// List this account's devices.
    List,
    /// Revoke a device, and every device it added, and rotate every vault
    /// this account owns. Needs the recovery kit.
    Revoke {
        /// Device id from `dern device list`.
        id: String,
    },
}

/// Runs a device subcommand.
pub async fn run(ctx: &Ctx, cmd: DeviceCommand) -> Result<i32> {
    match cmd {
        DeviceCommand::Join {
            login,
            name,
            kind,
            local,
        } => join(ctx, &login, &name, kind, relay(local)).await,
        DeviceCommand::Add {
            ticket,
            kit,
            yes,
            local,
        } => add(ctx, &ticket, kit, yes, relay(local)).await,
        DeviceCommand::List => list(ctx).await,
        DeviceCommand::Revoke { id } => revoke(ctx, &id).await,
    }
}

fn relay(local: bool) -> RelayChoice {
    if local {
        RelayChoice::LocalOnly
    } else {
        RelayChoice::Public
    }
}

struct JoinerUi<'a> {
    store: &'a TursoTrustStore,
    expected_did: &'a str,
}

#[async_trait]
impl JoinerHooks for JoinerUi<'_> {
    fn show_sas(&self, sas: &str) {
        println!("Pairing code: {sas}  (check it matches on the other device)");
    }

    async fn store_identity(
        &self,
        identity: &LocalIdentity,
        root: &RootRecord,
    ) -> dern_core::Result<()> {
        if identity.did != self.expected_did {
            return Err(dern_core::Error::Protocol(format!(
                "sponsor is {} but this device signed in as {}",
                identity.did, self.expected_did
            )));
        }
        self.store
            .pin_root(&identity.did, &VerifyingKey::from_bytes(&root.root_key)?)
            .await
    }
}

async fn join(
    ctx: &Ctx,
    login: &LoginArgs,
    name: &str,
    kind: Kind,
    relay: RelayChoice,
) -> Result<i32> {
    let ring = ctx.keyring()?;
    let mut contents: KeyringContents = ring.load()?;
    if contents.identity.is_some() {
        bail!("this device is already set up");
    }
    let net = ctx.sign_in(login).await?;
    let did = net.did().to_owned();
    let store = ctx.store(&contents).await?;

    contents.state = contents.state.handle(DeviceEvent::BeginPairing)?.0;
    ring.save(&contents)?;

    let listener = JoinerListener::bind(relay).await?;
    println!(
        "On an enrolled device, run:\n\n  dern device add {}\n",
        listener.ticket().encode()
    );
    println!("Waiting for the other device...");
    let machine = Joiner::new(JoinerContext {
        secret: listener.ticket().secret.clone(),
        keys: DeviceKeys::generate(),
        name: name.into(),
        kind: match kind {
            Kind::Full => DeviceKind::Full,
            Kind::Machine => DeviceKind::Machine,
        },
    });
    let outcome = async {
        let mut channel = listener.accept().await?;
        drive_joiner(
            machine,
            &mut channel,
            &JoinerUi {
                store: &store,
                expected_did: &did,
            },
        )
        .await
    }
    .await;
    listener.close().await;

    match outcome {
        Ok(identity) => {
            contents.state = contents
                .state
                .handle(DeviceEvent::Paired {
                    did: identity.did.clone(),
                    device: identity.device.id(),
                })?
                .0;
            contents.identity = Some(identity.clone());
            contents.session = Some(Ctx::session_config(&net, login).await);
            ring.save(&contents)?;
            println!("Enrolled as {} in {}.", identity.device.id(), identity.did);
            Ok(0)
        }
        Err(e) => {
            contents.state = contents.state.handle(DeviceEvent::PairingFailed)?.0;
            ring.save(&contents)?;
            Err(e.into())
        }
    }
}

struct SponsorUi<'a> {
    engine: &'a DernEngine,
    yes: bool,
}

#[async_trait]
impl SponsorHooks for SponsorUi<'_> {
    async fn approve(&self, device: &PendingDevice) -> bool {
        println!(
            "Device {:?} ({}, {}) wants to join.\nPairing code: {}",
            device.name,
            device.kind.as_str(),
            device.public.id,
            device.sas
        );
        if self.yes && device.kind == DeviceKind::Machine {
            return true;
        }
        print!("Does the code match on the new device? Approve? [y/N] ");
        let _ = std::io::stdout().flush();
        let mut line = String::new();
        std::io::stdin().read_line(&mut line).is_ok() && line.trim().eq_ignore_ascii_case("y")
    }

    async fn publish_device(&self, cert: &DeviceRecord) -> dern_core::Result<()> {
        self.engine.network().publish_device(cert).await
    }

    async fn wrap_vault_keys(&self, device: &DevicePublic) -> dern_core::Result<()> {
        let n = self.engine.wrap_for_new_device(device).await?;
        println!("Shared keys for {n} vault(s) with the new device.");
        Ok(())
    }
}

async fn add(ctx: &Ctx, ticket: &str, kit: bool, yes: bool, relay: RelayChoice) -> Result<i32> {
    let ticket = if ticket == "-" {
        let mut line = String::new();
        std::io::stdin().read_line(&mut line)?;
        line.trim().to_owned()
    } else {
        ticket.to_owned()
    };
    let ticket = PairingTicket::decode(&ticket)?;
    let (engine, _) = ctx.engine().await?;
    let (root, certifier) = if kit {
        let (root, _) = engine.my_records().await?;
        let account = context::account_keys()?;
        if account.root().verifying_key().as_slice() != root.root_key.as_slice() {
            bail!(
                "this recovery kit does not belong to {}",
                engine.identity().did
            );
        }
        (root, Certifier::Root(account))
    } else {
        engine
            .vouching_certifier()
            .await
            .context("this device cannot vouch for others; pass --kit to use the recovery kit")?
    };
    let me = engine.identity();
    let machine = Sponsor::new(SponsorContext {
        secret: ticket.secret.clone(),
        did: me.did.clone(),
        certifier,
        root,
        now: SystemClock.now(),
    });
    let (mut channel, endpoint) = connect_to_joiner(&ticket, relay)
        .await
        .context("connecting to the new device")?;
    let outcome = drive_sponsor(
        machine,
        &mut channel,
        &SponsorUi {
            engine: &engine,
            yes,
        },
    )
    .await;
    endpoint.close().await;
    let device = outcome?;
    println!("Enrolled {} ({}).", device.name, device.public.id);
    Ok(0)
}

async fn list(ctx: &Ctx) -> Result<i32> {
    let (engine, _) = ctx.engine().await?;
    let account = engine.devices().await?;
    let me = engine.identity().device.id();
    for (id, d) in &account.devices {
        let marker = if *id == me { "  (this device)" } else { "" };
        let added = d
            .issuer
            .as_ref()
            .map(|i| format!("  (added by {i})"))
            .unwrap_or_default();
        println!("{id}  {:<8} {}{marker}{added}", d.kind.as_str(), d.name);
    }
    for id in &account.revoked {
        println!("{id}  revoked");
    }
    Ok(0)
}

async fn revoke(ctx: &Ctx, id: &str) -> Result<i32> {
    let (engine, _) = ctx.engine().await?;
    let account = context::account_keys()?;
    let before = engine.devices().await?;
    let outcome = engine.revoke_device(&account, &DeviceId(id.into())).await?;
    drop(account);
    println!("Revoked {id}. Rotated {} vault(s).", outcome.rotated.len());
    let after = engine.devices().await?;
    for (other, d) in &before.devices {
        if other.0 != id && !after.devices.contains_key(other) {
            println!("Also revoked {other} ({}), which it added.", d.name);
        }
    }
    println!("Items in them are flagged: rotate those secrets at their source.");
    for (vault, why) in &outcome.failed {
        eprintln!("warning: {vault} was not rotated ({why}); run `dern vault rotate` on it");
    }
    Ok(i32::from(!outcome.failed.is_empty()))
}
