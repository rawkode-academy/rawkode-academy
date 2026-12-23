//! Re-authentication tickets.
//!
//! An operation that exports secrets, changes how the keyring is protected,
//! purges data, adds a device, grants ownership, pins an account's trust
//! anchor, loosens the session policy, deletes a passkey or revokes a device
//! needs fresh proof that the user is present. The facade issues a
//! [`Challenge`] for one [`ReauthScope`] and one account DID, verifies a
//! proof over [`Challenge::signed_message`], and turns the challenge into a
//! ticket. A ticket is good for one use, for that scope and DID only, for
//! [`TICKET_TTL_SECS`] on the boot clock, and never after a lock.
//!
//! An [`ReauthScope::Export`] challenge can also record that the user
//! acknowledged the risk of a plaintext or CXF export
//! ([`Tickets::begin_acknowledged`]). The acknowledgement then belongs to
//! the ticket the proof turns it into, and
//! [`Tickets::redeem_acknowledged`] refuses a ticket without one, so a
//! client cannot add it after the user proved their presence.

use std::collections::HashMap;
use std::fmt;

use crate::clock::Moment;
use crate::generation::{Generation, Guard};

/// How long a challenge or ticket lasts, in boot-clock seconds.
pub const TICKET_TTL_SECS: u64 = 60;

/// The domain-separation prefix of the message a proof signs.
pub const SIGNED_MESSAGE_PREFIX: &[u8] = b"dern-reauth-v1";

/// What a ticket allows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ReauthScope {
    /// A plaintext, CXF or backup export.
    Export,
    /// Changing how the keyring is protected.
    ChangeProtection,
    /// Purging the account's PDS data.
    Purge,
    /// Adding a device.
    AddDevice,
    /// Granting the owner role.
    GrantOwner,
    /// Pinning an account's trust anchor.
    ConfirmAccount,
    /// Loosening the session policy.
    LoosenPolicy,
    /// Deleting a passkey.
    DeletePasskey,
    /// Revoking a device.
    RevokeDevice,
    /// Trusting an app to name the website it shows.
    TrustApp,
}

impl ReauthScope {
    /// Every scope.
    pub const ALL: [Self; 10] = [
        Self::Export,
        Self::ChangeProtection,
        Self::Purge,
        Self::AddDevice,
        Self::GrantOwner,
        Self::ConfirmAccount,
        Self::LoosenPolicy,
        Self::DeletePasskey,
        Self::RevokeDevice,
        Self::TrustApp,
    ];

    /// The scope's name in the signed message. Never change one: existing
    /// enrolled signers sign it.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Export => "export",
            Self::ChangeProtection => "change-protection",
            Self::Purge => "purge",
            Self::AddDevice => "add-device",
            Self::GrantOwner => "grant-owner",
            Self::ConfirmAccount => "confirm-account",
            Self::LoosenPolicy => "loosen-policy",
            Self::DeletePasskey => "delete-passkey",
            Self::RevokeDevice => "revoke-device",
            Self::TrustApp => "trust-app",
        }
    }
}

/// A request for proof of presence.
#[derive(Clone, PartialEq, Eq)]
pub struct Challenge {
    nonce: [u8; 32],
    scope: ReauthScope,
    did: String,
    issued: Moment,
    acknowledged_risk: bool,
}

impl fmt::Debug for Challenge {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Challenge")
            .field("scope", &self.scope)
            .field("did", &self.did)
            .field("issued", &self.issued)
            .field("acknowledged_risk", &self.acknowledged_risk)
            .finish_non_exhaustive()
    }
}

impl Challenge {
    /// The challenge's nonce, which the client passes back with its proof.
    #[must_use]
    pub fn nonce(&self) -> [u8; 32] {
        self.nonce
    }

    /// The scope it is for.
    #[must_use]
    pub fn scope(&self) -> ReauthScope {
        self.scope
    }

    /// The account it is for.
    #[must_use]
    pub fn did(&self) -> &str {
        &self.did
    }

    /// When it was issued.
    #[must_use]
    pub fn issued(&self) -> Moment {
        self.issued
    }

    /// Whether the user acknowledged the risk of the export it is for.
    #[must_use]
    pub fn acknowledged_risk(&self) -> bool {
        self.acknowledged_risk
    }

    /// The message a presence proof signs:
    /// `"dern-reauth-v1" || nonce || len(scope) || scope || did`. The nonce
    /// is fixed-size and the scope length-prefixed, so no two challenges
    /// share a message.
    #[must_use]
    pub fn signed_message(&self) -> Vec<u8> {
        let scope = self.scope.as_str().as_bytes();
        let mut message =
            Vec::with_capacity(SIGNED_MESSAGE_PREFIX.len() + 32 + 1 + scope.len() + self.did.len());
        message.extend_from_slice(SIGNED_MESSAGE_PREFIX);
        message.extend_from_slice(&self.nonce);
        message.push(u8::try_from(scope.len()).expect("scope names are short"));
        message.extend_from_slice(scope);
        message.extend_from_slice(self.did.as_bytes());
        message
    }
}

/// A single-use permission for one scope and one account.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Ticket {
    id: [u8; 32],
}

impl Ticket {
    /// The opaque value the client passes back to redeem the ticket.
    #[must_use]
    pub fn id(&self) -> [u8; 32] {
        self.id
    }

    /// A ticket from the value the client passed back.
    #[must_use]
    pub fn from_id(id: [u8; 32]) -> Self {
        Self { id }
    }
}

impl fmt::Debug for Ticket {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Ticket(..)")
    }
}

/// Why a challenge or ticket was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TicketRefusal {
    /// No outstanding challenge or ticket has this value: it was never
    /// issued, was used already, or a lock voided it.
    Unknown,
    /// It is for another scope.
    WrongScope,
    /// It is for another account.
    WrongAccount,
    /// It is older than [`TICKET_TTL_SECS`], or its age cannot be measured
    /// on the boot clock.
    Expired,
    /// A lock ran since it was issued.
    Locked,
    /// The operation needs the user's acknowledgement of its risk, and the
    /// challenge did not record one.
    Unacknowledged,
}

impl fmt::Display for TicketRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Unknown => "re-authentication is not valid; authenticate again",
            Self::WrongScope => "re-authentication was for another operation",
            Self::WrongAccount => "re-authentication was for another account",
            Self::Expired => "re-authentication expired; authenticate again",
            Self::Locked => "Dern is locked",
            Self::Unacknowledged => "the export risk was not acknowledged before re-authentication",
        })
    }
}

impl std::error::Error for TicketRefusal {}

#[derive(Debug, Clone)]
struct Outstanding {
    scope: ReauthScope,
    did: String,
    issued: Moment,
    guard: Guard,
    acknowledged_risk: bool,
}

impl Outstanding {
    fn check(
        &self,
        generation: &Generation,
        scope: ReauthScope,
        did: &str,
        now: Moment,
    ) -> Result<(), TicketRefusal> {
        if !generation.still_valid(self.guard) {
            return Err(TicketRefusal::Locked);
        }
        if self.scope != scope {
            return Err(TicketRefusal::WrongScope);
        }
        if self.did != did {
            return Err(TicketRefusal::WrongAccount);
        }
        match now.boot_seconds_since(self.issued) {
            Some(age) if age < TICKET_TTL_SECS => Ok(()),
            _ => Err(TicketRefusal::Expired),
        }
    }
}

/// The challenges and tickets of one session, in memory only.
#[derive(Debug, Default)]
pub struct Tickets {
    challenges: HashMap<[u8; 32], Outstanding>,
    tickets: HashMap<[u8; 32], Outstanding>,
}

impl Tickets {
    /// No challenges and no tickets.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Issues a challenge for `scope` and `did` at `now`, with a nonce the
    /// facade drew from a CSPRNG. The challenge dies with the next lock.
    pub fn begin(
        &mut self,
        generation: &Generation,
        scope: ReauthScope,
        did: &str,
        nonce: [u8; 32],
        now: Moment,
    ) -> Challenge {
        self.issue(generation, scope, did, nonce, now, false)
    }

    /// Issues an [`ReauthScope::Export`] challenge, like [`Self::begin`],
    /// that records the user's acknowledgement of the export's risk. Only a
    /// ticket from such a challenge passes [`Self::redeem_acknowledged`].
    pub fn begin_acknowledged(
        &mut self,
        generation: &Generation,
        did: &str,
        nonce: [u8; 32],
        now: Moment,
    ) -> Challenge {
        self.issue(generation, ReauthScope::Export, did, nonce, now, true)
    }

    fn issue(
        &mut self,
        generation: &Generation,
        scope: ReauthScope,
        did: &str,
        nonce: [u8; 32],
        now: Moment,
        acknowledged_risk: bool,
    ) -> Challenge {
        self.prune(generation, now);
        self.challenges.insert(
            nonce,
            Outstanding {
                scope,
                did: did.to_owned(),
                issued: now,
                guard: generation.start(),
                acknowledged_risk,
            },
        );
        Challenge {
            nonce,
            scope,
            did: did.to_owned(),
            issued: now,
            acknowledged_risk,
        }
    }

    /// The outstanding challenge with `nonce`, for the facade to verify a
    /// proof against, without consuming it.
    #[must_use]
    pub fn challenge(&self, nonce: &[u8; 32]) -> Option<Challenge> {
        self.challenges.get(nonce).map(|c| Challenge {
            nonce: *nonce,
            scope: c.scope,
            did: c.did.clone(),
            issued: c.issued,
            acknowledged_risk: c.acknowledged_risk,
        })
    }

    /// Drops the challenge `nonce` unanswered, for example when its proof
    /// failed, so it cannot be answered again.
    pub fn cancel(&mut self, nonce: &[u8; 32]) {
        self.challenges.remove(nonce);
    }

    /// Turns the challenge `nonce` into a ticket, once the facade has
    /// verified the proof. The challenge is consumed whatever the outcome,
    /// and the ticket's lifetime still counts from the challenge.
    pub fn complete(
        &mut self,
        generation: &Generation,
        nonce: &[u8; 32],
        scope: ReauthScope,
        did: &str,
        ticket_id: [u8; 32],
        now: Moment,
    ) -> Result<Ticket, TicketRefusal> {
        let challenge = self
            .challenges
            .remove(nonce)
            .ok_or(TicketRefusal::Unknown)?;
        challenge.check(generation, scope, did, now)?;
        self.tickets.insert(ticket_id, challenge);
        Ok(Ticket { id: ticket_id })
    }

    /// Spends `ticket` on `scope` for `did`. A ticket is consumed by any
    /// attempt to redeem it, so a refused ticket cannot be retried.
    pub fn redeem(
        &mut self,
        generation: &Generation,
        ticket: Ticket,
        scope: ReauthScope,
        did: &str,
        now: Moment,
    ) -> Result<(), TicketRefusal> {
        let outstanding = self
            .tickets
            .remove(&ticket.id)
            .ok_or(TicketRefusal::Unknown)?;
        outstanding.check(generation, scope, did, now)
    }

    /// Spends `ticket` on an [`ReauthScope::Export`] that needs the user's
    /// acknowledgement of its risk, like [`Self::redeem`], and refuses it
    /// unless its challenge recorded one ([`Self::begin_acknowledged`]).
    pub fn redeem_acknowledged(
        &mut self,
        generation: &Generation,
        ticket: Ticket,
        did: &str,
        now: Moment,
    ) -> Result<(), TicketRefusal> {
        let outstanding = self
            .tickets
            .remove(&ticket.id)
            .ok_or(TicketRefusal::Unknown)?;
        outstanding.check(generation, ReauthScope::Export, did, now)?;
        if outstanding.acknowledged_risk {
            Ok(())
        } else {
            Err(TicketRefusal::Unacknowledged)
        }
    }

    /// Voids every challenge and ticket. The facade calls it on every lock,
    /// as well as bumping the generation.
    pub fn clear(&mut self) {
        self.challenges.clear();
        self.tickets.clear();
    }

    /// Drops challenges and tickets a lock voided or that expired.
    fn prune(&mut self, generation: &Generation, now: Moment) {
        let live = |o: &Outstanding| {
            generation.still_valid(o.guard)
                && now
                    .boot_seconds_since(o.issued)
                    .is_some_and(|age| age < TICKET_TTL_SECS)
        };
        self.challenges.retain(|_, o| live(o));
        self.tickets.retain(|_, o| live(o));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::{Clock as _, ManualClock};

    const DID: &str = "did:plc:alice";

    fn ticket(
        tickets: &mut Tickets,
        generation: &Generation,
        clock: &ManualClock,
        scope: ReauthScope,
    ) -> Ticket {
        let challenge = tickets.begin(generation, scope, DID, [1; 32], clock.now());
        tickets
            .complete(
                generation,
                &challenge.nonce(),
                scope,
                DID,
                [2; 32],
                clock.now(),
            )
            .unwrap()
    }

    #[test]
    fn a_ticket_is_single_use() {
        let (mut tickets, generation, clock) =
            (Tickets::new(), Generation::new(), ManualClock::new());
        let t = ticket(&mut tickets, &generation, &clock, ReauthScope::Export);
        assert_eq!(
            tickets.redeem(&generation, t, ReauthScope::Export, DID, clock.now()),
            Ok(())
        );
        assert_eq!(
            tickets.redeem(&generation, t, ReauthScope::Export, DID, clock.now()),
            Err(TicketRefusal::Unknown)
        );
    }

    #[test]
    fn a_ticket_is_bound_to_its_scope_and_account_and_is_spent_by_a_refusal() {
        let (mut tickets, generation, clock) =
            (Tickets::new(), Generation::new(), ManualClock::new());
        let t = ticket(&mut tickets, &generation, &clock, ReauthScope::Export);
        assert_eq!(
            tickets.redeem(&generation, t, ReauthScope::Purge, DID, clock.now()),
            Err(TicketRefusal::WrongScope)
        );
        assert_eq!(
            tickets.redeem(&generation, t, ReauthScope::Export, DID, clock.now()),
            Err(TicketRefusal::Unknown)
        );
        let t = ticket(&mut tickets, &generation, &clock, ReauthScope::Export);
        assert_eq!(
            tickets.redeem(
                &generation,
                t,
                ReauthScope::Export,
                "did:plc:mallory",
                clock.now()
            ),
            Err(TicketRefusal::WrongAccount)
        );
    }

    #[test]
    fn a_ticket_expires_at_sixty_seconds_on_the_boot_clock() {
        let (mut tickets, generation, clock) =
            (Tickets::new(), Generation::new(), ManualClock::new());
        let t = ticket(&mut tickets, &generation, &clock, ReauthScope::AddDevice);
        clock.advance(TICKET_TTL_SECS - 1);
        assert_eq!(
            tickets.redeem(&generation, t, ReauthScope::AddDevice, DID, clock.now()),
            Ok(())
        );
        let t = ticket(&mut tickets, &generation, &clock, ReauthScope::AddDevice);
        clock.advance(TICKET_TTL_SECS);
        assert_eq!(
            tickets.redeem(&generation, t, ReauthScope::AddDevice, DID, clock.now()),
            Err(TicketRefusal::Expired)
        );
        // Setting the wall clock back does not revive a ticket either.
        let t = ticket(&mut tickets, &generation, &clock, ReauthScope::AddDevice);
        clock.set_wall(0);
        assert_eq!(
            tickets.redeem(&generation, t, ReauthScope::AddDevice, DID, clock.now()),
            Err(TicketRefusal::Expired)
        );
    }

    #[test]
    fn a_lock_voids_tickets_and_challenges() {
        let (mut tickets, generation, clock) =
            (Tickets::new(), Generation::new(), ManualClock::new());
        let t = ticket(&mut tickets, &generation, &clock, ReauthScope::Purge);
        generation.bump();
        assert_eq!(
            tickets.redeem(&generation, t, ReauthScope::Purge, DID, clock.now()),
            Err(TicketRefusal::Locked)
        );
        // A challenge issued before a lock cannot become a ticket after it.
        let challenge = tickets.begin(&generation, ReauthScope::Purge, DID, [3; 32], clock.now());
        generation.bump();
        assert_eq!(
            tickets.complete(
                &generation,
                &challenge.nonce(),
                ReauthScope::Purge,
                DID,
                [4; 32],
                clock.now()
            ),
            Err(TicketRefusal::Locked)
        );
        // And clearing drops everything outstanding.
        let t = ticket(&mut tickets, &generation, &clock, ReauthScope::Purge);
        tickets.clear();
        assert_eq!(
            tickets.redeem(&generation, t, ReauthScope::Purge, DID, clock.now()),
            Err(TicketRefusal::Unknown)
        );
    }

    #[test]
    fn an_acknowledgement_belongs_to_the_challenge_and_its_ticket() {
        let (mut tickets, generation, clock) =
            (Tickets::new(), Generation::new(), ManualClock::new());
        // A ticket from a plain export challenge cannot pass for an
        // acknowledged one, and the refusal spends it.
        let t = ticket(&mut tickets, &generation, &clock, ReauthScope::Export);
        assert_eq!(
            tickets.redeem_acknowledged(&generation, t, DID, clock.now()),
            Err(TicketRefusal::Unacknowledged)
        );
        assert_eq!(
            tickets.redeem(&generation, t, ReauthScope::Export, DID, clock.now()),
            Err(TicketRefusal::Unknown)
        );
        let challenge = tickets.begin_acknowledged(&generation, DID, [5; 32], clock.now());
        assert!(challenge.acknowledged_risk());
        assert_eq!(challenge.scope(), ReauthScope::Export);
        assert!(
            tickets
                .challenge(&challenge.nonce())
                .unwrap()
                .acknowledged_risk()
        );
        let t = tickets
            .complete(
                &generation,
                &challenge.nonce(),
                ReauthScope::Export,
                DID,
                [6; 32],
                clock.now(),
            )
            .unwrap();
        assert_eq!(
            tickets.redeem_acknowledged(&generation, t, DID, clock.now()),
            Ok(())
        );
        // The other checks still apply.
        let challenge = tickets.begin_acknowledged(&generation, DID, [7; 32], clock.now());
        let t = tickets
            .complete(
                &generation,
                &challenge.nonce(),
                ReauthScope::Export,
                DID,
                [8; 32],
                clock.now(),
            )
            .unwrap();
        assert_eq!(
            tickets.redeem_acknowledged(&generation, t, "did:plc:mallory", clock.now()),
            Err(TicketRefusal::WrongAccount)
        );
    }

    #[test]
    fn a_cancelled_challenge_cannot_be_answered() {
        let (mut tickets, generation, clock) =
            (Tickets::new(), Generation::new(), ManualClock::new());
        let challenge = tickets.begin(&generation, ReauthScope::Purge, DID, [3; 32], clock.now());
        tickets.cancel(&challenge.nonce());
        assert!(tickets.challenge(&challenge.nonce()).is_none());
        assert_eq!(
            tickets.complete(
                &generation,
                &challenge.nonce(),
                ReauthScope::Purge,
                DID,
                [4; 32],
                clock.now()
            ),
            Err(TicketRefusal::Unknown)
        );
    }

    #[test]
    fn the_signed_message_binds_nonce_scope_and_account() {
        let (mut tickets, generation, clock) =
            (Tickets::new(), Generation::new(), ManualClock::new());
        let challenge = tickets.begin(&generation, ReauthScope::Export, DID, [9; 32], clock.now());
        let message = challenge.signed_message();
        let mut expected = b"dern-reauth-v1".to_vec();
        expected.extend_from_slice(&[9; 32]);
        expected.push(6);
        expected.extend_from_slice(b"export");
        expected.extend_from_slice(DID.as_bytes());
        assert_eq!(message, expected);
        let mut names: Vec<&str> = ReauthScope::ALL.iter().map(|s| s.as_str()).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), ReauthScope::ALL.len());
        assert!(format!("{challenge:?}").find("nonce").is_none());
    }
}
