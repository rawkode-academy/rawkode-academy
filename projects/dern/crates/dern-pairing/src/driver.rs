//! Generic drivers that run the pairing state machines over a channel.

use async_trait::async_trait;
use dern_core::fsm::StateMachine as _;
use dern_core::keys::{DevicePublic, LocalIdentity};
use dern_core::pairing::{
    Joiner, JoinerEffect, JoinerEvent, PendingDevice, Sponsor, SponsorEffect, SponsorEvent,
};
use dern_core::records::{DeviceRecord, RootRecord};
use dern_core::{Error, Result};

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
    /// Displays the short authentication string and asks whether the user
    /// confirms it matches the sponsor's device.
    async fn approve(&self, sas: &str) -> bool;
    /// Durably persists the enrolled identity (including device keys in the
    /// keyring) and pins the root record BEFORE `Ack` is sent to the sponsor.
    async fn store_identity(&self, identity: &LocalIdentity, root: &RootRecord) -> Result<()>;
}

/// Runs the sponsor side to completion. Returns the enrolled device.
pub async fn drive_sponsor(
    mut machine: Sponsor,
    channel: &mut dyn PairingChannel,
    hooks: &dyn SponsorHooks,
) -> Result<PendingDevice> {
    let mut event = match channel.recv().await {
        Ok(msg) => SponsorEvent::Received(msg),
        Err(e) => {
            let _ = channel.abort(false).await;
            return Err(e);
        }
    };
    loop {
        let (next, effects) = match machine.handle(event) {
            Ok(res) => res,
            Err(e) => {
                let _ = channel.abort(false).await;
                return Err(e);
            }
        };
        machine = next;
        let mut follow_up = None;
        let mut sent_reject = false;
        for effect in effects {
            let step: Result<()> = async {
                match effect {
                    SponsorEffect::AskApproval(device) => {
                        follow_up = Some(if hooks.approve(&device).await {
                            SponsorEvent::Approved
                        } else {
                            SponsorEvent::Rejected
                        });
                    }
                    SponsorEffect::PublishDevice(cert) => hooks.publish_device(&cert).await?,
                    SponsorEffect::Send(msg) => {
                        channel.send(&msg).await?;
                        if matches!(machine, Sponsor::Failed(_)) {
                            sent_reject = true;
                        }
                    }
                    SponsorEffect::WrapVaultKeys(device) => hooks.wrap_vault_keys(&device).await?,
                }
                Ok(())
            }
            .await;
            if let Err(e) = step {
                let _ = channel.abort(sent_reject).await;
                return Err(e);
            }
        }
        match &machine {
            Sponsor::Done(device) => {
                if let Err(e) = channel.finish().await {
                    let _ = channel.abort(false).await;
                    return Err(e);
                }
                return Ok(device.clone());
            }
            Sponsor::Failed(reason) => {
                let _ = channel.abort(sent_reject).await;
                return Err(Error::NotAuthorized(format!("pairing failed: {reason}")));
            }
            _ => {}
        }
        event = match follow_up {
            Some(e) => e,
            None => match channel.recv().await {
                Ok(msg) => SponsorEvent::Received(msg),
                Err(e) => {
                    let _ = channel.abort(false).await;
                    return Err(e);
                }
            },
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
        let (next, effects) = match machine.handle(event) {
            Ok(res) => res,
            Err(e) => {
                let _ = channel.abort(false).await;
                return Err(e);
            }
        };
        machine = next;
        let mut follow_up = None;
        let mut sent_reject = false;
        for effect in effects {
            let step: Result<()> = async {
                match effect {
                    JoinerEffect::AskApproval(sas) => {
                        follow_up = Some(if hooks.approve(&sas).await {
                            JoinerEvent::Approved
                        } else {
                            JoinerEvent::Rejected
                        });
                    }
                    JoinerEffect::StoreIdentity(identity, root) => {
                        // Persist the new device keys and pinned root BEFORE Ack
                        // is sent so a crash after Ack never strands the keypair.
                        hooks.store_identity(&identity, &root).await?;
                    }
                    JoinerEffect::Send(msg) => {
                        channel.send(&msg).await?;
                        if matches!(machine, Joiner::Failed(_)) {
                            sent_reject = true;
                        }
                    }
                }
                Ok(())
            }
            .await;
            if let Err(e) = step {
                let _ = channel.abort(sent_reject).await;
                return Err(e);
            }
        }
        match &machine {
            Joiner::Enrolled(identity) => {
                if let Err(e) = channel.finish().await {
                    let _ = channel.abort(false).await;
                    return Err(e);
                }
                return Ok((**identity).clone());
            }
            Joiner::Failed(reason) => {
                let _ = channel.abort(sent_reject).await;
                return Err(Error::NotAuthorized(format!("pairing failed: {reason}")));
            }
            _ => {}
        }
        event = match follow_up {
            Some(e) => e,
            None => match channel.recv().await {
                Ok(msg) => JoinerEvent::Received(msg),
                Err(e) => {
                    let _ = channel.abort(false).await;
                    return Err(e);
                }
            },
        };
    }
}
