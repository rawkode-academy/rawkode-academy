//! Runs a short-code introduction between two accounts
//! ([`dern_core::introduction`]) through the host's mailbox.

use std::time::Duration;

use async_trait::async_trait;
use dern_core::bundle::TrustAnchor;
use dern_core::fsm::StateMachine;
use dern_core::introduction::{
    Guest, Host, IntroductionEffect, IntroductionEvent, IntroductionPayload, IntroductionPost,
    IntroductionRole, Outcome, Peers, session_id,
};
use dern_core::ports::IntroductionMailbox;
use dern_core::{Error, Result};
use tokio::time::Instant;

/// How long the host waits for the guest to clean up before it deletes the
/// mailbox anyway.
const GUEST_GRACE: Duration = Duration::from_secs(30);

/// What the driver asks of the person.
#[async_trait]
pub trait IntroductionHooks: Send + Sync {
    /// Says the exchange is waiting for the other person.
    async fn waiting(&self, other: &str) {
        let _ = other;
    }
    /// Shows the code; returns whether the person says the other screen
    /// shows the same one.
    async fn approve(&self, code: &str) -> bool;
}

/// How often to poll the mailbox and how long to wait in all.
#[derive(Debug, Clone, Copy)]
pub struct IntroductionTiming {
    /// Between polls.
    pub poll: Duration,
    /// For the whole exchange.
    pub timeout: Duration,
}

impl Default for IntroductionTiming {
    fn default() -> Self {
        Self {
            poll: Duration::from_secs(1),
            timeout: Duration::from_mins(10),
        }
    }
}

enum Side {
    Host(Host),
    Guest(Guest),
}

impl Side {
    fn handle(self, event: IntroductionEvent) -> Result<(Self, Vec<IntroductionEffect>)> {
        Ok(match self {
            Self::Host(m) => {
                let (m, e) = m.handle(event)?;
                (Self::Host(m), e)
            }
            Self::Guest(m) => {
                let (m, e) = m.handle(event)?;
                (Self::Guest(m), e)
            }
        })
    }

    fn outcome(&self) -> Outcome {
        match self {
            Self::Host(m) => m.outcome(),
            Self::Guest(m) => m.outcome(),
        }
    }
}

struct Run<'a> {
    mailbox: &'a dyn IntroductionMailbox,
    role: IntroductionRole,
    host: String,
    guest: String,
    session: String,
    sent: u32,
    received: u32,
    deadline: Instant,
    timing: IntroductionTiming,
}

impl Run<'_> {
    /// The host keeps the mailbox until the guest has read the last message
    /// and cleaned up its own posts, so deleting it never races the guest's
    /// last read. Bounded by [`GUEST_GRACE`] and the exchange's deadline.
    async fn wait_for_guest_to_leave(&self) {
        let until = (Instant::now() + GUEST_GRACE).min(self.deadline);
        while Instant::now() < until {
            match self
                .mailbox
                .introduction_posts(&self.host, &self.guest, &self.session)
                .await
            {
                Ok(posts) if posts.iter().any(|p| p.from == IntroductionRole::Guest) => {}
                _ => return,
            }
            tokio::time::sleep(self.timing.poll).await;
        }
    }

    fn expired(&self) -> Result<()> {
        if Instant::now() >= self.deadline {
            Err(Error::Port {
                port: "introduction",
                detail: "the other person did not finish in time".into(),
            })
        } else {
            Ok(())
        }
    }

    async fn send(&mut self, payload: IntroductionPayload) -> Result<()> {
        let post = IntroductionPost {
            from: self.role,
            seq: self.sent,
            payload,
        };
        loop {
            match self
                .mailbox
                .post_introduction(&self.host, &self.session, &post)
                .await
            {
                Ok(()) => break,
                // The host has not opened the mailbox or let this account in
                // yet.
                Err(Error::NotFound(_) | Error::NotAuthorized(_))
                    if self.role == IntroductionRole::Guest && self.received == 0 =>
                {
                    self.expired()?;
                    tokio::time::sleep(self.timing.poll).await;
                }
                Err(e) => return Err(e),
            }
        }
        if !matches!(post.payload, IntroductionPayload::Reject { .. }) {
            self.sent += 1;
        }
        Ok(())
    }

    async fn recv(&mut self) -> Result<IntroductionPayload> {
        let other = match self.role {
            IntroductionRole::Host => IntroductionRole::Guest,
            IntroductionRole::Guest => IntroductionRole::Host,
        };
        loop {
            match self
                .mailbox
                .introduction_posts(&self.host, &self.guest, &self.session)
                .await
            {
                // Once the exchange has started, the other side's posts
                // vanishing means it cleaned up and left.
                Ok(posts) if self.received > 0 && !posts.iter().any(|p| p.from == other) => {
                    return Ok(IntroductionPayload::Reject {
                        reason: "the other side closed the exchange".into(),
                    });
                }
                Ok(posts) => {
                    let mut theirs = posts.into_iter().filter(|p| p.from == other);
                    if let Some(p) = theirs.find(|p| {
                        p.seq == self.received
                            || matches!(p.payload, IntroductionPayload::Reject { .. })
                    }) {
                        if !matches!(p.payload, IntroductionPayload::Reject { .. }) {
                            self.received += 1;
                        }
                        return Ok(p.payload);
                    }
                }
                // Before the host opens it, the guest waits; once the
                // exchange has started, a missing mailbox means the host
                // ended it.
                Err(Error::NotFound(_) | Error::NotAuthorized(_))
                    if self.role == IntroductionRole::Guest && self.received == 0 => {}
                Err(Error::NotFound(_)) => {
                    return Ok(IntroductionPayload::Reject {
                        reason: "the other side closed the exchange".into(),
                    });
                }
                Err(e) => return Err(e),
            }
            self.expired()?;
            tokio::time::sleep(self.timing.poll).await;
        }
    }
}

/// Runs this side of an introduction with `peers.other` to the end. Returns
/// the anchor to pin once the person confirmed matching codes, and fails,
/// pinning nothing, if they did not, the other side gave up or the network
/// interfered. The caller pins the anchor with
/// [`dern_core::engine::Engine::confirm_account`]. However the exchange
/// ends, the host deletes the mailbox and the guest its posts there.
pub async fn drive_introduction(
    mailbox: &dyn IntroductionMailbox,
    peers: Peers,
    hooks: &dyn IntroductionHooks,
    timing: IntroductionTiming,
) -> Result<TrustAnchor> {
    let role = peers.role()?;
    let session = session_id(&peers.me, &peers.other)?;
    let (host, guest) = match role {
        IntroductionRole::Host => (peers.me.clone(), peers.other.clone()),
        IntroductionRole::Guest => (peers.other.clone(), peers.me.clone()),
    };
    let other = peers.other.clone();
    let machine = match role {
        IntroductionRole::Host => {
            mailbox.open_introduction(&peers.other, &session).await?;
            Side::Host(Host::new(peers)?)
        }
        IntroductionRole::Guest => Side::Guest(Guest::new(peers)?),
    };
    let mut run = Run {
        mailbox,
        role,
        host,
        guest,
        session,
        sent: 0,
        received: 0,
        deadline: Instant::now() + timing.timeout,
        timing,
    };
    hooks.waiting(&other).await;
    let result = exchange(&mut run, machine, hooks).await;
    if role == IntroductionRole::Host {
        run.wait_for_guest_to_leave().await;
    }
    let _ = mailbox.close_introduction(&run.host, &run.session).await;
    result
}

async fn exchange(
    run: &mut Run<'_>,
    mut machine: Side,
    hooks: &dyn IntroductionHooks,
) -> Result<TrustAnchor> {
    let mut event = IntroductionEvent::Begin;
    let mut pinned = None;
    loop {
        let (next, effects) = match machine.handle(event) {
            Ok(r) => r,
            Err(e) => {
                let _ = run
                    .send(IntroductionPayload::Reject {
                        reason: "an unexpected message arrived".into(),
                    })
                    .await;
                return Err(e);
            }
        };
        machine = next;
        let mut follow_up = None;
        for effect in effects {
            match effect {
                IntroductionEffect::Send(p) => run.send(p).await?,
                IntroductionEffect::ShowCode(code) => {
                    follow_up = Some(IntroductionEvent::Decided(hooks.approve(&code).await));
                }
                IntroductionEffect::Pin(anchor) => pinned = Some(anchor),
            }
        }
        match machine.outcome() {
            Outcome::Confirmed => {
                return pinned.ok_or_else(|| Error::Protocol("confirmed without an anchor".into()));
            }
            Outcome::Declined(reason) => {
                return Err(Error::NotAuthorized(format!(
                    "nothing was confirmed: {reason}"
                )));
            }
            Outcome::Running => {}
        }
        event = match follow_up {
            Some(e) => e,
            None => IntroductionEvent::Received(run.recv().await?),
        };
    }
}
