//! `dern device ...`: pairing, listing and revoking devices.

use std::io::{IsTerminal as _, Write as _};
use std::sync::Arc;

use anyhow::{Context as _, Result, bail};
use async_trait::async_trait;
use clap::{Subcommand, ValueEnum};
use dern_core::crypto::VerifyingKey;
use dern_core::device::{DeviceEvent, DeviceState};
use dern_core::fsm::StateMachine as _;
use dern_core::keys::{DeviceId, DeviceKeys, DeviceKind, DevicePublic, LocalIdentity};
use dern_core::pairing::{
    Certifier, Joiner, JoinerContext, PairingRole, PendingDevice, Sponsor, SponsorContext,
};
use dern_core::ports::{Clock as _, Publisher as _, SystemClock, TrustStore as _};
use dern_core::records::{DeviceRecord, RootRecord};
use dern_pairing::{
    JoinerHooks, MailboxChannel, PairingChannel as _, PairingTicket, SponsorHooks, drive_joiner,
    drive_sponsor,
};
use dern_store::{AccountProfile, Keyring, PassphraseProtector, TursoTrustStore};
use zeroize::Zeroizing;

use crate::LoginArgs;
use crate::commands::account::default_profile_label;
use crate::context::{self, Ctx, DernEngine, sanitize_terminal};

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
    /// On a NEW device: show a pairing code (or use one an enrolled device
    /// shows) and wait to be enrolled. The devices meet through your PDS.
    Join {
        #[command(flatten)]
        login: LoginArgs,
        /// Name of this device.
        #[arg(long, default_value = "cli")]
        name: String,
        /// Kind of device.
        #[arg(long, value_enum, default_value = "full")]
        kind: Kind,
        /// The `dernpair:` ticket the enrolled device showed (from `dern
        /// device add` with no ticket), or `-` to read it from stdin.
        /// Without it, this device shows one.
        #[arg(long)]
        ticket: Option<String>,
    },
    /// On an ENROLLED device: enroll a new device. This device vouches for
    /// it, so no recovery kit is needed; revoking this device later also
    /// revokes the new one.
    Add {
        /// The `dernpair:` ticket the new device showed, or `-` to read it
        /// from stdin (keeps it out of shell history). Without it, this
        /// device shows one for `dern device join --ticket` or the app to
        /// scan.
        ticket: Option<String>,
        /// Certify with the root key from the recovery kit instead, so the
        /// new device does not depend on this one.
        #[arg(long)]
        kit: bool,
    },
    /// List this account's devices.
    List,
    /// Revoke a device, and every device it added, and rotate every vault
    /// this account owns. Needs the recovery kit.
    Revoke {
        /// Device id from `dern device list`.
        id: String,
    },
    /// Rotate the account's root and account keys, publishing a signed
    /// `RootRotationRecord` transition and re-wrapping account envelopes.
    RotateRoot {
        /// Account uses 2SKD (Master Password + Secret Key) instead of a
        /// legacy Recovery Kit.
        #[arg(long = "2skd")]
        two_skd: bool,
        /// Also generate a fresh `DERN-A1-...` Secret Key (with `--2skd`).
        #[arg(long)]
        rotate_secret_key: bool,
    },
}

/// Runs a device subcommand.
pub async fn run(ctx: &Ctx, cmd: DeviceCommand) -> Result<i32> {
    match cmd {
        DeviceCommand::Join {
            login,
            name,
            kind,
            ticket,
        } => join(ctx, &login, &name, kind, ticket.as_deref()).await,
        DeviceCommand::Add { ticket, kit } => add(ctx, ticket.as_deref(), kit).await,
        DeviceCommand::List => list(ctx).await,
        DeviceCommand::Revoke { id } => revoke(ctx, &id).await,
        DeviceCommand::RotateRoot {
            two_skd,
            rotate_secret_key,
        } => rotate_root(ctx, two_skd, rotate_secret_key).await,
    }
}

/// Reads an interactive yes/no pairing confirmation strictly from the
/// controlling terminal (`/dev/tty`), never from `stdin`, so piped tickets
/// cannot inject an automated `y`.
async fn read_tty_approval(prompt: &'static str) -> bool {
    let res = tokio::task::spawn_blocking(move || -> Result<bool> {
        #[cfg(unix)]
        {
            use std::io::BufRead as _;
            let mut tty = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open("/dev/tty")
                .context("opening /dev/tty")?;
            tty.write_all(prompt.as_bytes())?;
            tty.flush()?;
            let mut reader = std::io::BufReader::new(tty);
            let mut line = Zeroizing::new(String::new());
            if reader.read_line(&mut line)? == 0 {
                return Ok(false);
            }
            Ok(line.trim().eq_ignore_ascii_case("y"))
        }
        #[cfg(not(unix))]
        {
            let _ = prompt;
            bail!("interactive pairing confirmation requires a controlling terminal")
        }
    })
    .await;
    match res {
        Ok(Ok(approved)) => approved,
        Ok(Err(e)) => {
            eprintln!(
                "cannot read pairing approval from /dev/tty: {}",
                sanitize_terminal(&e.to_string())
            );
            false
        }
        Err(e) => {
            eprintln!(
                "pairing approval prompt failed: {}",
                sanitize_terminal(&e.to_string())
            );
            false
        }
    }
}

/// Reads a ticket from the argument, or from stdin for `-` (using hidden prompt
/// on a TTY to keep it out of scrollback); without one, makes a fresh ticket
/// and shows it, with `hint` saying what to run on the other device.
fn ticket_or_show(arg: Option<&str>, hint: &str, did: &str) -> Result<PairingTicket> {
    match arg {
        Some("-") => {
            let line = Zeroizing::new(if std::io::stdin().is_terminal() {
                rpassword::prompt_password("Pairing ticket: ").context("reading pairing ticket")?
            } else {
                let mut buf = String::new();
                std::io::stdin().read_line(&mut buf)?;
                buf
            });
            Ok(PairingTicket::decode(line.trim())?)
        }
        Some(t) => Ok(PairingTicket::decode(t)?),
        None => {
            let ticket = PairingTicket::generate().with_did_hint(did);
            let text = ticket.encode();
            println!(
                "Scan this with the Dern app, or {hint}:\n\n  {}\n",
                text.as_str()
            );
            println!("{}", qr(&text));
            drop(text);
            println!("Waiting for the other device...");
            Ok(ticket)
        }
    }
}

/// Renders text as a QR code with half-block characters, dark on light.
fn qr(text: &str) -> String {
    use qrcode::render::unicode::Dense1x2;
    qrcode::QrCode::new(text.as_bytes()).map_or_else(
        |_| String::new(),
        |code| {
            code.render::<Dense1x2>()
                .dark_color(Dense1x2::Light)
                .light_color(Dense1x2::Dark)
                .build()
        },
    )
}

struct JoinerUi<'a> {
    ctx: &'a Ctx,
    passphrase: Zeroizing<String>,
    store: &'a TursoTrustStore,
    expected_did: &'a str,
    net: &'a dern_atproto::AtprotoNetwork,
    login: &'a LoginArgs,
}

#[async_trait]
impl JoinerHooks for JoinerUi<'_> {
    async fn approve(&self, sas: &str) -> bool {
        println!(
            "Pairing code: {}  (check it matches on the other device)",
            sanitize_terminal(sas)
        );
        read_tty_approval("Does the code match on the other device? Approve? [y/N] ").await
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
        // Pin the root key and persist LocalIdentity to the keyring BEFORE Ack
        // is sent so a failure or crash after Ack never strands the enrolled keypair.
        self.store
            .pin_root(&identity.did, &VerifyingKey::from_bytes(&root.root_key)?)
            .await?;

        let path = self.ctx.keyring_path();
        let mut passphrase = self.passphrase.clone();
        let identity = identity.clone();
        let session = Ctx::session_config(self.net, self.login).await;
        let join = tokio::task::spawn_blocking(move || -> dern_core::Result<()> {
            let protector = PassphraseProtector::new(std::mem::take(&mut *passphrase))?;
            let ring = Keyring::new(&path, protector);
            ring.update(|contents| {
                contents.sync_active_profile();
                if contents
                    .profile(&identity.did)
                    .is_some_and(|p| p.identity.is_some())
                {
                    return Err(dern_core::Error::Protocol(
                        "this account is already set up on this device".into(),
                    ));
                }
                let (state, _) = DeviceState::Fresh
                    .handle(DeviceEvent::BeginPairing)?
                    .0
                    .handle(DeviceEvent::Paired {
                        did: identity.did.clone(),
                        device: identity.device.id(),
                    })?;
                let label = default_profile_label(Some(&session), contents.profiles().is_empty());
                contents.add_profile(AccountProfile::new(
                    label,
                    identity.did.clone(),
                    Some(identity.clone()),
                    state,
                    Some(session),
                ))?;
                contents.switch_profile(&identity.did)?;
                Ok(())
            })
        })
        .await;
        match join {
            Ok(res) => res,
            Err(e) => Err(dern_core::Error::port(
                "keyring",
                format!("persisting paired identity failed: {e}"),
            )),
        }
    }
}

#[allow(clippy::too_many_lines)] // multi-step device pairing handshake + keyring update
async fn join(
    ctx: &Ctx,
    login: &LoginArgs,
    name: &str,
    kind: Kind,
    ticket: Option<&str>,
) -> Result<i32> {
    let ring = ctx.setup_keyring()?;
    let passphrase = ctx.passphrase()?;
    let mut contents = ring.load()?;
    contents.sync_active_profile();
    let fresh_device = contents.profiles().is_empty() && contents.identity.is_none();
    // Recover from an earlier killed `device join` that left state in Pairing
    // without an identity.
    if fresh_device && matches!(contents.state, DeviceState::Pairing) {
        contents.state = contents.state.handle(DeviceEvent::PairingFailed)?.0;
        ring.save(&contents)?;
    }
    if fresh_device {
        ctx.discard_store()?;
    }
    let net = ctx.sign_in(login).await?;
    let did = net.did().to_owned();
    if contents.profile(&did).is_some_and(|p| p.identity.is_some()) {
        bail!(
            "account {} is already set up on this device",
            sanitize_terminal(&did)
        );
    }
    let store = ctx.store(&contents).await?;
    let db_key = contents.db_key.clone();

    let ticket = ticket_or_show(
        ticket,
        "on an enrolled device run `dern device add -` and paste it",
        &did,
    )?;
    if let Some(hint) = &ticket.did_hint
        && hint != &did
    {
        bail!(
            "pairing ticket is for {}, not {}",
            sanitize_terminal(hint),
            sanitize_terminal(&did)
        );
    }

    if fresh_device {
        ring.update(|c| {
            c.sync_active_profile();
            if c.identity.is_some() || !c.profiles().is_empty() {
                return Err(dern_core::Error::Protocol(
                    "this device setup state changed concurrently".into(),
                ));
            }
            c.db_key = db_key;
            c.state = c.state.clone().handle(DeviceEvent::BeginPairing)?.0;
            Ok(())
        })?;
    }

    let machine = Joiner::new(JoinerContext {
        secret: ticket.secret.clone(),
        expected_did: did.clone(),
        keys: DeviceKeys::generate(),
        name: name.into(),
        kind: match kind {
            Kind::Full => DeviceKind::Full,
            Kind::Machine => DeviceKind::Machine,
        },
    });

    let outcome: Result<LocalIdentity> = async {
        let mut channel =
            MailboxChannel::open_shared(Arc::new(net.clone()), &ticket.secret, PairingRole::Joiner)
                .await?;
        let res = drive_joiner(
            machine,
            &mut channel,
            &JoinerUi {
                ctx,
                passphrase,
                store: &store,
                expected_did: &did,
                net: &net,
                login,
            },
        )
        .await;
        if res.is_err() {
            let _ = channel.abort(false).await;
        }
        Ok(res?)
    }
    .await;

    match outcome {
        Ok(identity) => {
            println!(
                "Enrolled as {} in {}.",
                identity.device.id(),
                sanitize_terminal(&identity.did)
            );
            Ok(0)
        }
        Err(e) => {
            if fresh_device {
                let _ = ring.try_update(|c| {
                    if c.identity.is_none()
                        && c.profiles().is_empty()
                        && matches!(c.state, DeviceState::Pairing)
                    {
                        c.state = c.state.clone().handle(DeviceEvent::PairingFailed)?.0;
                        Ok(Some(()))
                    } else {
                        Ok(None)
                    }
                });
            }
            Err(e)
        }
    }
}

struct SponsorUi<'a> {
    engine: &'a DernEngine,
}

#[async_trait]
impl SponsorHooks for SponsorUi<'_> {
    async fn approve(&self, device: &PendingDevice) -> bool {
        println!(
            "Device \"{}\" ({}, {}) wants to join.\nPairing code: {}",
            sanitize_terminal(&device.name),
            device.kind.as_str(),
            device.public.id,
            sanitize_terminal(&device.sas)
        );
        read_tty_approval("Does the code match on the new device? Approve? [y/N] ").await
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

async fn add(ctx: &Ctx, ticket: Option<&str>, kit: bool) -> Result<i32> {
    let (engine, _) = ctx.engine().await?;
    let (root, certifier) = if kit {
        let (root, _) = engine.my_records().await?;
        let account = context::account_keys()?;
        if account.root().verifying_key().as_slice() != root.root_key.as_slice() {
            bail!(
                "this recovery kit does not belong to {}",
                sanitize_terminal(&engine.identity().did)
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
    let ticket = ticket_or_show(
        ticket,
        "run `dern device join --ticket -` and paste it",
        &me.did,
    )?;
    if let Some(hint) = &ticket.did_hint
        && hint != &me.did
    {
        bail!(
            "pairing ticket is for {}, not {}",
            sanitize_terminal(hint),
            sanitize_terminal(&me.did)
        );
    }
    let machine = Sponsor::new(SponsorContext {
        secret: ticket.secret.clone(),
        did: me.did.clone(),
        certifier,
        root,
        now: SystemClock.now(),
    });
    let mut channel = MailboxChannel::open_shared(
        Arc::new(engine.network().clone()),
        &ticket.secret,
        PairingRole::Sponsor,
    )
    .await
    .context("opening the pairing mailbox on your PDS")?;
    let outcome = drive_sponsor(machine, &mut channel, &SponsorUi { engine: &engine }).await;
    if outcome.is_err() {
        let _ = channel.abort(false).await;
    }
    let device = outcome?;
    println!(
        "Enrolled {} ({}).",
        sanitize_terminal(&device.name),
        device.public.id
    );
    Ok(0)
}

async fn list(ctx: &Ctx) -> Result<i32> {
    let (engine, _) = ctx.engine().await?;
    let account = engine.devices().await?;
    let me = engine.identity().device.id();
    if ctx.is_json() {
        let active: Vec<serde_json::Value> = account
            .devices
            .iter()
            .map(|(id, d)| {
                serde_json::json!({
                    "deviceId": id.0,
                    "kind": d.kind.as_str(),
                    "name": d.name,
                    "isCurrentDevice": *id == me,
                    "issuer": d.issuer.as_ref().map(|i| &i.0),
                    "revoked": false,
                })
            })
            .collect();
        let revoked: Vec<String> = account.revoked.iter().map(|id| id.0.clone()).collect();
        context::print_json(&serde_json::json!({
            "did": account.did,
            "devices": active,
            "revoked": revoked,
        }))?;
        return Ok(0);
    }
    for (id, d) in &account.devices {
        let marker = if *id == me { "  (this device)" } else { "" };
        let added = d
            .issuer
            .as_ref()
            .map(|i| format!("  (added by {})", sanitize_terminal(&i.0)))
            .unwrap_or_default();
        println!(
            "{}  {:<8} {}{marker}{added}",
            sanitize_terminal(&id.0),
            d.kind.as_str(),
            sanitize_terminal(&d.name)
        );
    }
    for id in &account.revoked {
        println!("{}  revoked", sanitize_terminal(&id.0));
    }
    Ok(0)
}

async fn revoke(ctx: &Ctx, id: &str) -> Result<i32> {
    let (engine, _) = ctx.engine().await?;
    let account = context::account_keys()?;
    let before = engine.devices().await?;
    let outcome = engine.revoke_device(&account, &DeviceId(id.into())).await?;
    drop(account);
    println!(
        "Revoked {}. Rotated {} vault(s).",
        sanitize_terminal(id),
        outcome.rotated.len()
    );
    let after = engine.devices().await?;
    for (other, d) in &before.devices {
        if other.0 != id && !after.devices.contains_key(other) {
            println!(
                "Also revoked {} ({}), which it added.",
                sanitize_terminal(&other.0),
                sanitize_terminal(&d.name)
            );
        }
    }
    println!("Items in them are flagged: rotate those secrets at their source.");
    for (vault, why) in &outcome.failed {
        eprintln!(
            "warning: {} was not rotated ({}); run `dern vault rotate` on it",
            sanitize_terminal(vault.as_str()),
            sanitize_terminal(why)
        );
    }
    Ok(i32::from(!outcome.failed.is_empty()))
}

async fn rotate_root(ctx: &Ctx, two_skd: bool, rotate_secret_key: bool) -> Result<i32> {
    if rotate_secret_key && !two_skd {
        bail!("--rotate-secret-key requires --2skd");
    }
    let (engine, _) = ctx.engine().await?;
    if two_skd {
        let master_pw = context::master_password(false, "Master Password: ")?;
        let sk = context::secret_key()?;
        let (rot, next_sk) = engine
            .rotate_root_key_2skd(&master_pw, &sk, rotate_secret_key)
            .await?;
        println!("Rotated account root key (seq {}).", rot.seq);
        if let Some(new_sk) = next_sk {
            let shown = new_sk.display();
            println!("New Secret Key (DERN-A1). Save this offline or export with `dern kit pdf`:");
            println!("  {}", shown.as_str());
        }
    } else {
        let old_account = context::account_keys()?;
        let new_kit = if let Ok(raw) = std::env::var("DERN_NEW_RECOVERY_KIT") {
            dern_core::recovery::RecoveryKit::parse(&raw)?
        } else {
            let k = dern_core::recovery::RecoveryKit::generate();
            crate::commands::account::show_and_confirm_kit(&k)?;
            k
        };
        let rot = engine
            .rotate_root_key(&old_account, &new_kit.account_keys())
            .await?;
        drop(old_account);
        drop(new_kit);
        println!("Rotated account root key (seq {}).", rot.seq);
    }
    let anchor = engine.trust_anchor().await?;
    println!("New trust anchor: {anchor}");
    Ok(0)
}
