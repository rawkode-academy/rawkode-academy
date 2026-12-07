//! Generic drivers that run the pairing state machines over a channel.

use async_trait::async_trait;
use kist_core::fsm::StateMachine as _;
use kist_core::keys::{DevicePublic, LocalIdentity};
use kist_core::pairing::{
    Joiner, JoinerEffect, JoinerEvent, PendingDevice, Sponsor, SponsorEffect, SponsorEvent,
};
use kist_core::records::{DeviceRecord, RootRecord};
use kist_core::{Error, Result};

use crate::channel::PairingChannel;

/// What the sponsor's driver does with [`SponsorEffect`]s.
#[async_trait]
pub trait SponsorHooks: Send + Sync {
    /// Shows the device and its code; returns whether the user approved.
    async fn approve(&self, device: &PendingDevice) -> bool;
    /// Publishes the new device's certificate.
    async fn publish_device(&self, cert: &DeviceRecord) -> Result<()>;
    /// Wraps vault keys to the new device.
    async fn wrap_vault_keys(&self, device: &DevicePublic) -> Result<()>;
}

/// What the joiner's driver does with [`JoinerEffect`]s.
#[async_trait]
pub trait JoinerHooks: Send + Sync {
    /// Displays the short authentication string.
    fn show_sas(&self, sas: &str);
    /// Persists the enrolled identity and pins the root record.
    async fn store_identity(&self, identity: &LocalIdentity, root: &RootRecord) -> Result<()>;
}

/// Runs the sponsor side to completion. Returns the enrolled device.
pub async fn drive_sponsor(
    mut machine: Sponsor,
    channel: &mut dyn PairingChannel,
    hooks: &dyn SponsorHooks,
) -> Result<PendingDevice> {
    let mut event = SponsorEvent::Received(channel.recv().await?);
    loop {
        let (next, effects) = machine.handle(event)?;
        machine = next;
        let mut follow_up = None;
        for effect in effects {
            match effect {
                SponsorEffect::AskApproval(device) => {
                    follow_up = Some(if hooks.approve(&device).await {
                        SponsorEvent::Approved
                    } else {
                        SponsorEvent::Rejected
                    });
                }
                SponsorEffect::PublishDevice(cert) => hooks.publish_device(&cert).await?,
                SponsorEffect::Send(msg) => channel.send(&msg).await?,
                SponsorEffect::WrapVaultKeys(device) => hooks.wrap_vault_keys(&device).await?,
            }
        }
        match &machine {
            Sponsor::Done(device) => {
                channel.finish().await?;
                return Ok(device.clone());
            }
            Sponsor::Failed(reason) => {
                return Err(Error::NotAuthorized(format!("pairing failed: {reason}")));
            }
            _ => {}
        }
        event = match follow_up {
            Some(e) => e,
            None => SponsorEvent::Received(channel.recv().await?),
        };
    }
}

/// Runs the joiner side to completion. Returns the new identity.
pub async fn drive_joiner(
    mut machine: Joiner,
    channel: &mut dyn PairingChannel,
    hooks: &dyn JoinerHooks,
) -> Result<LocalIdentity> {
    let mut event = JoinerEvent::Begin;
    loop {
        let (next, effects) = machine.handle(event)?;
        machine = next;
        for effect in effects {
            match effect {
                JoinerEffect::ShowSas(sas) => hooks.show_sas(&sas),
                JoinerEffect::Send(msg) => channel.send(&msg).await?,
                JoinerEffect::StoreIdentity(identity, root) => {
                    hooks.store_identity(&identity, &root).await?;
                }
            }
        }
        match &machine {
            Joiner::Enrolled(identity) => {
                channel.finish().await?;
                return Ok((**identity).clone());
            }
            Joiner::Failed(reason) => {
                return Err(Error::NotAuthorized(format!("pairing failed: {reason}")));
            }
            _ => {}
        }
        event = JoinerEvent::Received(channel.recv().await?);
    }
}
