//! Message pipes for pairing.

use std::time::Duration;

use async_trait::async_trait;
use dern_core::pairing::{PairingMessage, PairingPost, PairingRole, PairingSecret};
use dern_core::ports::PairingMailbox;
use dern_core::{Error, Result};
use tokio::sync::mpsc;
use tokio::time::Instant;

/// Carries pairing messages between the two devices.
#[async_trait]
pub trait PairingChannel: Send {
    /// Sends one message.
    async fn send(&mut self, msg: &PairingMessage) -> Result<()>;
    /// Receives one message.
    async fn recv(&mut self) -> Result<PairingMessage>;
    /// Called once this side's machine has finished successfully.
    async fn finish(&mut self) -> Result<()> {
        Ok(())
    }
}

/// A [`PairingChannel`] through a [`PairingMailbox`] on the account's PDS.
/// Each side posts numbered messages and polls for the other side's next
/// one.
pub struct MailboxChannel<'a> {
    mailbox: &'a dyn PairingMailbox,
    session: String,
    role: PairingRole,
    sent: u32,
    received: u32,
    poll: Duration,
    timeout: Duration,
}

impl<'a> MailboxChannel<'a> {
    /// Opens the session's mailbox for one side. Waits up to ten minutes
    /// for each message from the other side.
    pub async fn open(
        mailbox: &'a dyn PairingMailbox,
        secret: &PairingSecret,
        role: PairingRole,
    ) -> Result<Self> {
        let session = secret.session_id();
        mailbox.open_session(&session).await?;
        Ok(Self {
            mailbox,
            session,
            role,
            sent: 0,
            received: 0,
            poll: Duration::from_secs(1),
            timeout: Duration::from_mins(10),
        })
    }

    /// Changes how often to poll and how long to wait for each message.
    #[must_use]
    pub fn with_timing(mut self, poll: Duration, timeout: Duration) -> Self {
        self.poll = poll;
        self.timeout = timeout;
        self
    }

    /// Deletes the mailbox, for when pairing failed or was abandoned.
    pub async fn close(&self) -> Result<()> {
        self.mailbox.close_session(&self.session).await
    }
}

#[async_trait]
impl PairingChannel for MailboxChannel<'_> {
    async fn send(&mut self, msg: &PairingMessage) -> Result<()> {
        let post = PairingPost {
            from: self.role,
            seq: self.sent,
            message: msg.clone(),
        };
        self.mailbox.post(&self.session, &post).await?;
        self.sent += 1;
        Ok(())
    }

    async fn recv(&mut self) -> Result<PairingMessage> {
        let deadline = Instant::now() + self.timeout;
        let peer = self.role.peer();
        loop {
            // The first post at the expected position wins. One planted by
            // the PDS fails its MAC check and ends the pairing, which the
            // PDS could do anyway by dropping messages.
            let next = self
                .mailbox
                .posts(&self.session)
                .await?
                .into_iter()
                .find(|p| p.from == peer && p.seq == self.received);
            if let Some(post) = next {
                self.received += 1;
                return Ok(post.message);
            }
            if Instant::now() >= deadline {
                return Err(Error::port(
                    "pairing",
                    format!("the other device did not answer within {:?}", self.timeout),
                ));
            }
            tokio::time::sleep(self.poll).await;
        }
    }

    async fn finish(&mut self) -> Result<()> {
        // The sponsor reads last (the joiner's acknowledgement), so it
        // clears the mailbox.
        if self.role == PairingRole::Sponsor {
            self.close().await?;
        }
        Ok(())
    }
}

/// An in-process [`PairingChannel`], for tests.
pub struct MemoryChannel {
    tx: mpsc::UnboundedSender<PairingMessage>,
    rx: mpsc::UnboundedReceiver<PairingMessage>,
}

impl MemoryChannel {
    /// Creates two connected ends.
    #[must_use]
    pub fn pair() -> (Self, Self) {
        let (a_tx, b_rx) = mpsc::unbounded_channel();
        let (b_tx, a_rx) = mpsc::unbounded_channel();
        (Self { tx: a_tx, rx: a_rx }, Self { tx: b_tx, rx: b_rx })
    }
}

#[async_trait]
impl PairingChannel for MemoryChannel {
    async fn send(&mut self, msg: &PairingMessage) -> Result<()> {
        self.tx
            .send(msg.clone())
            .map_err(|e| Error::port("memory channel", e))
    }

    async fn recv(&mut self) -> Result<PairingMessage> {
        self.rx
            .recv()
            .await
            .ok_or_else(|| Error::port("memory channel", "closed"))
    }
}
