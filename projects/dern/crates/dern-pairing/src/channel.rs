//! Message pipes for pairing.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use dern_core::pairing::{PairingMessage, PairingPost, PairingRole, PairingSecret};
use dern_core::ports::PairingMailbox;
use dern_core::{Error, Result};
use tokio::sync::mpsc;
use tokio::time::Instant;

const DEFAULT_POLL: Duration = Duration::from_secs(1);
const DEFAULT_TIMEOUT: Duration = Duration::from_mins(10);
const MAX_BACKOFF: Duration = Duration::from_secs(30);
const MAX_REJECT_GRACE: Duration = Duration::from_secs(3);
const MAX_WRITE_RETRIES: usize = 5;
const MAX_RECV_CONSECUTIVE_ERRORS: usize = 8;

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
    /// Called when pairing fails, is rejected, or is aborted. When
    /// `wait_for_peer` is true (this side just sent `Reject`), the channel
    /// waits briefly so the peer can read it before closing the mailbox.
    async fn abort(&mut self, wait_for_peer: bool) -> Result<()> {
        let _ = wait_for_peer;
        Ok(())
    }
}

enum MailboxBackend<'a> {
    Borrowed(&'a dyn PairingMailbox),
    Shared(Arc<dyn PairingMailbox>),
}

impl MailboxBackend<'_> {
    fn as_mailbox(&self) -> &dyn PairingMailbox {
        match self {
            Self::Borrowed(m) => *m,
            Self::Shared(m) => m.as_ref(),
        }
    }
}

fn is_transient(err: &Error) -> bool {
    matches!(
        err,
        Error::Port { port, .. } if *port != "session-expired" && *port != "memory channel"
    )
}

fn backoff_with_jitter(base: Duration, attempt: usize) -> Duration {
    let shift = u32::try_from(attempt).unwrap_or(10).min(10);
    let capped = base.saturating_mul(1u32 << shift).min(MAX_BACKOFF);
    let jitter_pct = u32::from(dern_core::crypto::random::<1>()[0]) % 25;
    (capped.saturating_mul(100 + jitter_pct)) / 100
}

/// A [`PairingChannel`] through a [`PairingMailbox`] on the account's PDS.
/// Each side posts numbered messages and polls for the other side's next
/// one.
pub struct MailboxChannel<'a> {
    mailbox: MailboxBackend<'a>,
    session: String,
    role: PairingRole,
    sent: u32,
    received: u32,
    sent_posts: Vec<PairingMessage>,
    received_posts: Vec<PairingMessage>,
    poll: Duration,
    timeout: Duration,
    deadline: Instant,
    closed: Arc<AtomicBool>,
}

impl<'a> MailboxChannel<'a> {
    /// Opens the session's mailbox for one side. Bounds the entire pairing
    /// session to ten minutes by default.
    pub async fn open(
        mailbox: &'a dyn PairingMailbox,
        secret: &PairingSecret,
        role: PairingRole,
    ) -> Result<Self> {
        Self::open_backend(MailboxBackend::Borrowed(mailbox), secret, role).await
    }

    /// Opens the session's mailbox from a shared [`Arc`], which also deletes
    /// an unclosed mailbox if the channel is dropped on cancellation.
    pub async fn open_shared(
        mailbox: Arc<dyn PairingMailbox>,
        secret: &PairingSecret,
        role: PairingRole,
    ) -> Result<Self> {
        Self::open_backend(MailboxBackend::Shared(mailbox), secret, role).await
    }

    async fn open_backend(
        mailbox: MailboxBackend<'a>,
        secret: &PairingSecret,
        role: PairingRole,
    ) -> Result<Self> {
        let session = secret.session_id();
        let deadline = Instant::now() + DEFAULT_TIMEOUT;
        let base = Duration::from_millis(250);
        for attempt in 0..=MAX_WRITE_RETRIES {
            match mailbox.as_mailbox().open_session(&session).await {
                Ok(()) => {
                    return Ok(Self {
                        mailbox,
                        session,
                        role,
                        sent: 0,
                        received: 0,
                        sent_posts: Vec::new(),
                        received_posts: Vec::new(),
                        poll: DEFAULT_POLL,
                        timeout: DEFAULT_TIMEOUT,
                        deadline,
                        closed: Arc::new(AtomicBool::new(false)),
                    });
                }
                Err(e) if is_transient(&e) && attempt < MAX_WRITE_RETRIES => {
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    if remaining.is_zero() {
                        return Err(e);
                    }
                    let delay = backoff_with_jitter(base, attempt).min(remaining);
                    tokio::time::sleep(delay).await;
                }
                Err(e) => return Err(e),
            }
        }
        unreachable!("loop returns on final attempt")
    }

    /// Changes how often to poll and the total pairing timeout across the
    /// entire session.
    #[must_use]
    pub fn with_timing(mut self, poll: Duration, timeout: Duration) -> Self {
        self.poll = poll;
        self.timeout = timeout;
        self.deadline = Instant::now() + timeout;
        self
    }

    /// Deletes the mailbox, for when pairing failed or was abandoned. Safe to
    /// call more than once.
    pub async fn close(&self) -> Result<()> {
        if self.closed.load(Ordering::Acquire) {
            return Ok(());
        }
        let base = self
            .poll
            .clamp(Duration::from_millis(5), Duration::from_millis(250));
        for attempt in 0..=2 {
            match self.mailbox.as_mailbox().close_session(&self.session).await {
                Ok(()) => {
                    self.closed.store(true, Ordering::Release);
                    return Ok(());
                }
                Err(e) if is_transient(&e) && attempt < 2 => {
                    tokio::time::sleep(backoff_with_jitter(base, attempt)).await;
                }
                Err(e) => return Err(e),
            }
        }
        unreachable!("loop returns on final attempt")
    }
}

impl Drop for MailboxChannel<'_> {
    fn drop(&mut self) {
        if let MailboxBackend::Shared(mailbox) = &self.mailbox
            && !self.closed.swap(true, Ordering::AcqRel)
            && let Ok(handle) = tokio::runtime::Handle::try_current()
        {
            let mailbox = Arc::clone(mailbox);
            let session = self.session.clone();
            handle.spawn(async move {
                let _ = mailbox.close_session(&session).await;
            });
        }
    }
}

#[async_trait]
impl PairingChannel for MailboxChannel<'_> {
    async fn send(&mut self, msg: &PairingMessage) -> Result<()> {
        if Instant::now() >= self.deadline {
            return Err(Error::port(
                "pairing",
                format!("pairing timed out after {:?}", self.timeout),
            ));
        }
        let post = PairingPost {
            from: self.role,
            seq: self.sent,
            message: msg.clone(),
        };
        let base = self
            .poll
            .clamp(Duration::from_millis(2), Duration::from_millis(500));
        for attempt in 0..=MAX_WRITE_RETRIES {
            match self.mailbox.as_mailbox().post(&self.session, &post).await {
                Ok(()) => {
                    self.sent += 1;
                    self.sent_posts.push(msg.clone());
                    return Ok(());
                }
                Err(e) if is_transient(&e) && attempt < MAX_WRITE_RETRIES => {
                    let remaining = self.deadline.saturating_duration_since(Instant::now());
                    if remaining.is_zero() {
                        return Err(e);
                    }
                    let delay = backoff_with_jitter(base, attempt).min(remaining);
                    tokio::time::sleep(delay).await;
                }
                Err(e) => return Err(e),
            }
        }
        unreachable!("loop returns on final attempt")
    }

    async fn recv(&mut self) -> Result<PairingMessage> {
        let peer = self.role.peer();
        let mut consecutive_errors = 0usize;
        let base = self
            .poll
            .clamp(Duration::from_millis(2), Duration::from_millis(500));
        loop {
            match self.mailbox.as_mailbox().posts(&self.session).await {
                Ok(posts) => {
                    consecutive_errors = 0;
                    let mut seen_own = BTreeSet::new();
                    let mut seen_peer = BTreeSet::new();
                    let mut next_post = None;
                    for post in posts {
                        if post.from == self.role {
                            if !seen_own.insert(post.seq) {
                                return Err(Error::Protocol(format!(
                                    "duplicate pairing post from own role at seq {}",
                                    post.seq
                                )));
                            }
                            if post.seq >= self.sent {
                                return Err(Error::Protocol(format!(
                                    "forged pairing post claiming own role at seq {}",
                                    post.seq
                                )));
                            }
                            if self.sent_posts.get(post.seq as usize) != Some(&post.message) {
                                return Err(Error::Protocol(format!(
                                    "altered pairing post from own role at seq {}",
                                    post.seq
                                )));
                            }
                            continue;
                        }
                        if post.from != peer {
                            return Err(Error::Protocol(
                                "unexpected pairing role in mailbox".into(),
                            ));
                        }
                        if !seen_peer.insert(post.seq) {
                            return Err(Error::Protocol(format!(
                                "duplicate pairing post from peer at seq {}",
                                post.seq
                            )));
                        }
                        if post.seq < self.received {
                            if self.received_posts.get(post.seq as usize) != Some(&post.message) {
                                return Err(Error::Protocol(format!(
                                    "replayed or altered peer pairing post at seq {}",
                                    post.seq
                                )));
                            }
                        } else if post.seq == self.received {
                            next_post = Some(post.message);
                        }
                    }
                    if let Some(msg) = next_post {
                        self.received += 1;
                        self.received_posts.push(msg.clone());
                        return Ok(msg);
                    }
                    let remaining = self.deadline.saturating_duration_since(Instant::now());
                    if remaining.is_zero() {
                        return Err(Error::port(
                            "pairing",
                            format!("the other device did not answer within {:?}", self.timeout),
                        ));
                    }
                    tokio::time::sleep(self.poll.min(remaining)).await;
                }
                Err(e) if is_transient(&e) && consecutive_errors < MAX_RECV_CONSECUTIVE_ERRORS => {
                    let attempt = consecutive_errors;
                    consecutive_errors += 1;
                    let remaining = self.deadline.saturating_duration_since(Instant::now());
                    if remaining.is_zero() {
                        return Err(e);
                    }
                    let delay = backoff_with_jitter(base, attempt).min(remaining);
                    tokio::time::sleep(delay).await;
                }
                Err(e) => return Err(e),
            }
        }
    }

    async fn finish(&mut self) -> Result<()> {
        // The sponsor reads last (the joiner's acknowledgement), so it
        // clears the mailbox. Mark the joiner's handle finished so its
        // `Drop` impl does not race `close_session` before the sponsor reads
        // `Ack` (while an unfinished/cancelled joiner still cleans up on drop).
        if self.role == PairingRole::Sponsor {
            self.close().await?;
        } else {
            self.closed.store(true, Ordering::Release);
        }
        Ok(())
    }

    async fn abort(&mut self, wait_for_peer: bool) -> Result<()> {
        if self.closed.load(Ordering::Acquire) {
            return Ok(());
        }
        if wait_for_peer {
            let grace = self.poll.saturating_mul(3).min(MAX_REJECT_GRACE);
            let remaining = self.deadline.saturating_duration_since(Instant::now());
            let delay = grace.min(remaining);
            if !delay.is_zero() {
                tokio::time::sleep(delay).await;
            }
        }
        self.close().await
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
