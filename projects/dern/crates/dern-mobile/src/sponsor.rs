//! Adding a device from the phone: the phone vouches for it.

use std::sync::Arc;

use async_trait::async_trait;
use dern_core::keys::DevicePublic;
use dern_core::pairing::{PairingRole, PendingDevice, Sponsor, SponsorContext};
use dern_core::ports::{Clock as _, Publisher as _, SystemClock};
use dern_core::records::DeviceRecord;
use dern_pairing::{MailboxChannel, PairingTicket, SponsorHooks, drive_sponsor};

use crate::{DernClient, DernError, DeviceSummary, MobileEngine, ReauthTicket, Result};

/// What the app shows while the phone adds another device. Called from
/// Rust's threads.
#[uniffi::export(with_foreign)]
pub trait SponsorListener: Send + Sync {
    /// Show this pairing ticket as a QR code for the new device to scan, or
    /// for its user to paste into `dern device join --ticket -`.
    fn show_ticket(&self, ticket: String);
    /// The new device's name, kind and pairing code. Block until the user
    /// has compared the code with the one on the new device; return
    /// whether they approve. Called on a thread that may block.
    fn approve(&self, name: String, kind: String, code: String) -> bool;
}

pub(crate) struct PhoneSponsor<'a> {
    pub(crate) client: &'a DernClient,
    /// The lock generation when the session started. The engine was taken
    /// before any later lock, so every step checks the app is still unlocked.
    pub(crate) generation: u64,
    pub(crate) engine: &'a Arc<MobileEngine>,
    pub(crate) listener: Arc<dyn SponsorListener>,
}

impl PhoneSponsor<'_> {
    /// Whether the app has stayed unlocked under the same engine since the
    /// session started, enforcing any expired session deadline.
    async fn still_unlocked(&self) -> bool {
        let guard = self.client.unlocked_guard().await;
        self.client.unlocked_since(self.generation)
            && guard
                .as_ref()
                .is_some_and(|u| Arc::ptr_eq(&u.engine, self.engine))
    }

    async fn require_unlocked(&self) -> dern_core::Result<()> {
        if self.still_unlocked().await {
            Ok(())
        } else {
            Err(dern_core::Error::NotAuthorized(
                "Dern locked while adding the device".into(),
            ))
        }
    }
}

#[async_trait]
impl SponsorHooks for PhoneSponsor<'_> {
    async fn approve(&self, device: &PendingDevice) -> bool {
        if !self.still_unlocked().await {
            return false;
        }
        let listener = Arc::clone(&self.listener);
        let (name, kind, code) = (
            device.name.clone(),
            device.kind.as_str().to_owned(),
            device.sas.clone(),
        );
        // A lock while the code is on screen refuses it at once, and an
        // approval tapped after the app locked does not count.
        self.client
            .wait_for_approval(self.generation, move || listener.approve(name, kind, code))
            .await
    }

    async fn publish_device(&self, cert: &DeviceRecord) -> dern_core::Result<()> {
        self.require_unlocked().await?;
        self.engine.network().publish_device(cert).await
    }

    async fn wrap_vault_keys(&self, device: &DevicePublic) -> dern_core::Result<()> {
        self.require_unlocked().await?;
        self.engine.wrap_for_new_device(device).await.map(|_| ())
    }
}

#[uniffi::export(async_runtime = "tokio")]
impl DernClient {
    /// Adds a device to this account, vouched for by this phone, so no
    /// recovery credential is needed. Uses `ticket` if the user scanned one from
    /// the new device (`dern device join` shows one), or else shows a
    /// ticket for the new device to use. Revoking this phone later also
    /// revokes the device it added.
    pub async fn add_device(
        &self,
        ticket: Option<String>,
        listener: Arc<dyn SponsorListener>,
    ) -> Result<DeviceSummary> {
        self.refuse_without_reauth("adding a device").await?;
        self.sponsor_device(ticket, listener).await
    }

    /// [`Self::add_device`] that needs `reauth`, a
    /// [`crate::ReauthScope::AddDevice`] ticket, spent before any ticket is
    /// shown or the pairing mailbox is opened.
    pub async fn add_device_with_reauth(
        &self,
        reauth: ReauthTicket,
        ticket: Option<String>,
        listener: Arc<dyn SponsorListener>,
    ) -> Result<DeviceSummary> {
        let generation = self.lock_generation();
        let engine = self
            .redeem_reauth(&reauth, dern_session::reauth::ReauthScope::AddDevice)
            .await?;
        self.sponsor_device_in(generation, engine, ticket, listener)
            .await
    }
}

impl DernClient {
    /// Runs the sponsor side of adding a device; see
    /// [`DernClient::add_device`].
    async fn sponsor_device(
        &self,
        ticket: Option<String>,
        listener: Arc<dyn SponsorListener>,
    ) -> Result<DeviceSummary> {
        let generation = self.lock_generation();
        let engine = self.engine().await?;
        self.sponsor_device_in(generation, engine, ticket, listener)
            .await
    }

    /// [`Self::sponsor_device`] for the account of `engine`, unless a lock
    /// ran since `generation`.
    async fn sponsor_device_in(
        &self,
        generation: u64,
        engine: Arc<MobileEngine>,
        ticket: Option<String>,
        listener: Arc<dyn SponsorListener>,
    ) -> Result<DeviceSummary> {
        let ticket = if let Some(t) = ticket {
            let decoded = PairingTicket::decode(&t)?;
            if let Some(hint) = &decoded.did_hint
                && hint != &engine.identity().did
            {
                return Err(DernError::new(format!(
                    "pairing ticket is for {hint}, not {}",
                    engine.identity().did
                )));
            }
            decoded
        } else {
            let t = PairingTicket::generate().with_did_hint(&engine.identity().did);
            listener.show_ticket((*t.encode()).clone());
            t
        };
        let (root, certifier) = engine.vouching_certifier().await?;
        let machine = Sponsor::new(SponsorContext {
            secret: ticket.secret.clone(),
            did: engine.identity().did.clone(),
            certifier,
            root,
            now: SystemClock.now(),
        });
        let mailbox: Arc<dyn dern_core::ports::PairingMailbox> = Arc::new(engine.network().clone());
        let mut channel =
            MailboxChannel::open_shared(mailbox, &ticket.secret, PairingRole::Sponsor).await?;
        let outcome = drive_sponsor(
            machine,
            &mut channel,
            &PhoneSponsor {
                client: self,
                generation,
                engine: &engine,
                listener,
            },
        )
        .await;
        let device = outcome.map_err(DernError::from)?;
        let me_id = engine.identity().device.id().to_string();
        let me_name = engine.identity().name.clone();
        Ok(DeviceSummary {
            id: device.public.id.to_string(),
            name: device.name,
            kind: device.kind.as_str().to_owned(),
            this_device: false,
            issuer_id: Some(me_id),
            issuer_name: Some(me_name),
            revoked: false,
        })
    }
}
