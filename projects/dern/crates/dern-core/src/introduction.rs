//! Confirming another account with a short code, as two state machines: the
//! [`Host`] (the account whose DID sorts first) and the [`Guest`].
//!
//! Dern pins another account's root key only after a person confirms it out
//! of band. Comparing a 64-digit fingerprint is slow, so two people can
//! instead compare a six-digit code on their two screens. A code computed
//! only from the two published roots could be ground by a malicious PDS in
//! about a million tries, so the code also covers a nonce from each side,
//! exchanged with commit-then-reveal: the host commits to its root and nonce,
//! the guest then sends its nonce, and only then does the host reveal. The
//! guest refuses a reveal that does not open the commitment. Neither side
//! can pick its share after seeing the other's, so an attacker in the middle
//! gets one guess per run, and a miss shows as two different codes.
//!
//! ```text
//! Host                                        Guest
//!   │ Commit{dids, H(dids, fp(host), nH)} ───▶ │
//!   │ ◀──────────────────────── Nonce{nG}      │
//!   │ Reveal{nH} ────────────────────────────▶ │ check commitment
//!   │ show code, ask the person                │ show code, ask the person
//!   │ confirm: pin guest root                  │ confirm: pin host root
//! ```
//!
//! The messages are neither encrypted nor signed: they carry only DIDs, a
//! commitment and nonces, and neither side trusts the other's keys yet. The
//! code is the authentication. A forged or reordered message can only make
//! the exchange fail. The design and the attack argument are in
//! `docs/contact-verification.md`; `specs/introduction.qnt` models it.

use serde::{Deserialize, Serialize};

use crate::bundle::TrustAnchor;
use crate::crypto;
use crate::encoding::{Bytes, Transcript, hex};
use crate::fsm::StateMachine;
use crate::{Error, Result};

/// Digits in the code both people compare.
pub const CODE_DIGITS: u32 = 6;

const NONCE_LEN: usize = 32;

/// Which side of an introduction this account plays.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum IntroductionRole {
    /// The account whose DID sorts first. It hosts the mailbox and commits.
    Host,
    /// The other account.
    Guest,
}

impl IntroductionRole {
    /// The wire name, used in record keys.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Host => "host",
            Self::Guest => "guest",
        }
    }

    /// The role `me` plays when introducing itself to `other`.
    pub fn for_pair(me: &str, other: &str) -> Result<Self> {
        match me.cmp(other) {
            std::cmp::Ordering::Less => Ok(Self::Host),
            std::cmp::Ordering::Greater => Ok(Self::Guest),
            std::cmp::Ordering::Equal => Err(Error::Protocol(
                "an account cannot verify itself with a code".into(),
            )),
        }
    }
}

/// The two accounts in an introduction, as one side sees them: its own DID
/// and root fingerprint, and the other's DID and the root fingerprint it
/// fetched for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Peers {
    /// This account's DID.
    pub me: String,
    /// This account's root key fingerprint (hex SHA-256, as `dern anchor`
    /// prints it).
    pub my_fingerprint: String,
    /// The other account's DID.
    pub other: String,
    /// The root fingerprint this side fetched for the other account.
    pub other_fingerprint: String,
}

impl Peers {
    /// Which side this account plays.
    pub fn role(&self) -> Result<IntroductionRole> {
        IntroductionRole::for_pair(&self.me, &self.other)
    }

    fn host_guest(&self) -> Result<(&str, &str, &str, &str)> {
        Ok(match self.role()? {
            IntroductionRole::Host => (
                &self.me,
                &self.my_fingerprint,
                &self.other,
                &self.other_fingerprint,
            ),
            IntroductionRole::Guest => (
                &self.other,
                &self.other_fingerprint,
                &self.me,
                &self.my_fingerprint,
            ),
        })
    }

    /// The anchor confirming the code pins.
    #[must_use]
    pub fn other_anchor(&self) -> TrustAnchor {
        TrustAnchor {
            did: self.other.clone(),
            fingerprint: self.other_fingerprint.clone(),
        }
    }
}

/// The mailbox's name for a pair of accounts: both sides derive it, so the
/// guest knows where to look without being told. Not secret.
pub fn session_id(a: &str, b: &str) -> Result<String> {
    let (host, guest) = match IntroductionRole::for_pair(a, b)? {
        IntroductionRole::Host => (a, b),
        IntroductionRole::Guest => (b, a),
    };
    let mut t = Transcript::new("dern/v1/intro-session");
    t.append_str("host", host).append_str("guest", guest);
    Ok(hex(&t.digest()[..16]))
}

/// A message in an introduction mailbox.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum IntroductionPayload {
    /// Host → guest: the commitment to the host's root and nonce.
    #[serde(rename_all = "camelCase")]
    Commit {
        /// The host's DID.
        host_did: String,
        /// The guest's DID.
        guest_did: String,
        /// `H(dids, host fingerprint, host nonce)`.
        commitment: Bytes,
    },
    /// Guest → host: the guest's nonce.
    Nonce {
        /// 32 random bytes.
        nonce: Bytes,
    },
    /// Host → guest: the nonce the commitment covered.
    Reveal {
        /// The host's nonce.
        nonce: Bytes,
    },
    /// Either side: the exchange is over without a match. Unauthenticated,
    /// so it can only end an exchange, never complete one.
    Reject {
        /// Why, for the other person.
        reason: String,
    },
}

/// A message as it sits in the mailbox.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IntroductionPost {
    /// The side that says it sent it.
    pub from: IntroductionRole,
    /// Position among that side's messages, from 0.
    pub seq: u32,
    /// The message.
    pub payload: IntroductionPayload,
}

impl IntroductionPost {
    /// The record key the post is stored under.
    #[must_use]
    pub fn rkey(&self) -> String {
        match self.payload {
            IntroductionPayload::Reject { .. } => format!("{}-r", self.from.as_str()),
            _ => format!("{}-{}", self.from.as_str(), self.seq),
        }
    }
}

fn commitment(host: &str, host_fp: &str, guest: &str, nonce: &[u8]) -> [u8; 32] {
    let mut t = Transcript::new("dern/v1/intro-commit");
    t.append_str("host", host)
        .append_str("hostFingerprint", host_fp)
        .append_str("guest", guest)
        .append("hostNonce", nonce);
    t.digest()
}

/// The code both screens show, as `123 456`.
fn code(peers: &Peers, host_nonce: &[u8], guest_nonce: &[u8]) -> Result<String> {
    let (host, host_fp, guest, guest_fp) = peers.host_guest()?;
    let mut t = Transcript::new("dern/v1/intro-code");
    t.append_str("host", host)
        .append_str("hostFingerprint", host_fp)
        .append_str("guest", guest)
        .append_str("guestFingerprint", guest_fp)
        .append("hostNonce", host_nonce)
        .append("guestNonce", guest_nonce);
    let d = t.digest();
    let mut first = [0u8; 8];
    first.copy_from_slice(&d[..8]);
    let n = u64::from_be_bytes(first) % 10u64.pow(CODE_DIGITS);
    let s = format!("{n:06}");
    Ok(format!("{} {}", &s[..3], &s[3..]))
}

fn check_nonce(nonce: &Bytes) -> Result<()> {
    if nonce.as_slice().len() == NONCE_LEN {
        Ok(())
    } else {
        Err(Error::malformed("introduction nonce", "expected 32 bytes"))
    }
}

/// Inputs to either side.
#[derive(Debug, Clone)]
pub enum IntroductionEvent {
    /// Start the exchange.
    Begin,
    /// A message from the other side.
    Received(IntroductionPayload),
    /// The person compared the codes: `true` if they match.
    Decided(bool),
}

/// Work either side asks its driver to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IntroductionEffect {
    /// Post this message to the mailbox.
    Send(IntroductionPayload),
    /// Show the code and ask the person whether it matches the other screen.
    ShowCode(String),
    /// The person confirmed: pin this anchor
    /// ([`crate::engine::Engine::confirm_account`]).
    Pin(TrustAnchor),
}

/// How an introduction ended, or where it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Still running.
    Running,
    /// The person confirmed and the other account is pinned.
    Confirmed,
    /// The person said the codes differ, or the other side gave up.
    Declined(String),
}

/// The host: the account whose DID sorts first.
#[derive(Debug)]
pub struct Host {
    peers: Peers,
    state: HostState,
}

#[derive(Debug)]
enum HostState {
    Start,
    AwaitingNonce { nonce: Bytes },
    AwaitingDecision,
    Done(Outcome),
}

impl Host {
    /// A host for `peers`. Fails unless this account's DID sorts first.
    pub fn new(peers: Peers) -> Result<Self> {
        if peers.role()? != IntroductionRole::Host {
            return Err(Error::Protocol(format!(
                "{} sorts after {}, so it is the guest",
                peers.me, peers.other
            )));
        }
        Ok(Self {
            peers,
            state: HostState::Start,
        })
    }

    /// How it ended, or [`Outcome::Running`].
    #[must_use]
    pub fn outcome(&self) -> Outcome {
        match &self.state {
            HostState::Done(o) => o.clone(),
            _ => Outcome::Running,
        }
    }
}

impl StateMachine for Host {
    type Event = IntroductionEvent;
    type Effect = IntroductionEffect;

    fn state_name(&self) -> &'static str {
        match self.state {
            HostState::Start => "Start",
            HostState::AwaitingNonce { .. } => "AwaitingNonce",
            HostState::AwaitingDecision => "AwaitingDecision",
            HostState::Done(_) => "Done",
        }
    }

    fn handle(mut self, event: IntroductionEvent) -> Result<(Self, Vec<IntroductionEffect>)> {
        let state = std::mem::replace(&mut self.state, HostState::Start);
        let (next, effects) = match (state, event) {
            (_, IntroductionEvent::Received(IntroductionPayload::Reject { reason })) => (
                HostState::Done(Outcome::Declined(format!(
                    "the other side gave up: {reason}"
                ))),
                vec![],
            ),
            (HostState::Start, IntroductionEvent::Begin) => {
                let nonce = Bytes::from(crypto::random::<NONCE_LEN>().to_vec());
                let c = commitment(
                    &self.peers.me,
                    &self.peers.my_fingerprint,
                    &self.peers.other,
                    nonce.as_slice(),
                );
                (
                    HostState::AwaitingNonce { nonce },
                    vec![IntroductionEffect::Send(IntroductionPayload::Commit {
                        host_did: self.peers.me.clone(),
                        guest_did: self.peers.other.clone(),
                        commitment: Bytes::from(c.to_vec()),
                    })],
                )
            }
            (
                HostState::AwaitingNonce { nonce },
                IntroductionEvent::Received(IntroductionPayload::Nonce { nonce: guest }),
            ) => {
                check_nonce(&guest)?;
                let shown = code(&self.peers, nonce.as_slice(), guest.as_slice())?;
                (
                    HostState::AwaitingDecision,
                    vec![
                        IntroductionEffect::Send(IntroductionPayload::Reveal { nonce }),
                        IntroductionEffect::ShowCode(shown),
                    ],
                )
            }
            (HostState::AwaitingDecision, IntroductionEvent::Decided(true)) => (
                HostState::Done(Outcome::Confirmed),
                vec![IntroductionEffect::Pin(self.peers.other_anchor())],
            ),
            (HostState::AwaitingDecision, IntroductionEvent::Decided(false)) => (
                HostState::Done(Outcome::Declined("the codes did not match".into())),
                vec![IntroductionEffect::Send(IntroductionPayload::Reject {
                    reason: "the codes did not match".into(),
                })],
            ),
            (state, event) => {
                self.state = state;
                return Err(Error::Protocol(format!(
                    "introduction host in {} cannot handle {event:?}",
                    self.state_name()
                )));
            }
        };
        self.state = next;
        Ok((self, effects))
    }

    fn is_terminal(&self) -> bool {
        matches!(self.state, HostState::Done(_))
    }
}

/// The guest: the account whose DID sorts second.
#[derive(Debug)]
pub struct Guest {
    peers: Peers,
    state: GuestState,
}

#[derive(Debug)]
enum GuestState {
    AwaitingCommit,
    AwaitingReveal { commitment: Bytes, nonce: Bytes },
    AwaitingDecision,
    Done(Outcome),
}

impl Guest {
    /// A guest for `peers`. Fails unless this account's DID sorts second.
    pub fn new(peers: Peers) -> Result<Self> {
        if peers.role()? != IntroductionRole::Guest {
            return Err(Error::Protocol(format!(
                "{} sorts before {}, so it is the host",
                peers.me, peers.other
            )));
        }
        Ok(Self {
            peers,
            state: GuestState::AwaitingCommit,
        })
    }

    /// How it ended, or [`Outcome::Running`].
    #[must_use]
    pub fn outcome(&self) -> Outcome {
        match &self.state {
            GuestState::Done(o) => o.clone(),
            _ => Outcome::Running,
        }
    }
}

impl StateMachine for Guest {
    type Event = IntroductionEvent;
    type Effect = IntroductionEffect;

    fn state_name(&self) -> &'static str {
        match self.state {
            GuestState::AwaitingCommit => "AwaitingCommit",
            GuestState::AwaitingReveal { .. } => "AwaitingReveal",
            GuestState::AwaitingDecision => "AwaitingDecision",
            GuestState::Done(_) => "Done",
        }
    }

    fn handle(mut self, event: IntroductionEvent) -> Result<(Self, Vec<IntroductionEffect>)> {
        let state = std::mem::replace(&mut self.state, GuestState::AwaitingCommit);
        let (next, effects) = match (state, event) {
            (_, IntroductionEvent::Received(IntroductionPayload::Reject { reason })) => (
                GuestState::Done(Outcome::Declined(format!(
                    "the other side gave up: {reason}"
                ))),
                vec![],
            ),
            (GuestState::AwaitingCommit, IntroductionEvent::Begin) => {
                (GuestState::AwaitingCommit, vec![])
            }
            (
                GuestState::AwaitingCommit,
                IntroductionEvent::Received(IntroductionPayload::Commit {
                    host_did,
                    guest_did,
                    commitment,
                }),
            ) => {
                if host_did != self.peers.other || guest_did != self.peers.me {
                    self.state = GuestState::AwaitingCommit;
                    return Err(Error::Protocol(
                        "the introduction names different accounts".into(),
                    ));
                }
                if commitment.as_slice().len() != 32 {
                    self.state = GuestState::AwaitingCommit;
                    return Err(Error::malformed(
                        "introduction commitment",
                        "expected 32 bytes",
                    ));
                }
                let nonce = Bytes::from(crypto::random::<NONCE_LEN>().to_vec());
                (
                    GuestState::AwaitingReveal {
                        commitment,
                        nonce: nonce.clone(),
                    },
                    vec![IntroductionEffect::Send(IntroductionPayload::Nonce {
                        nonce,
                    })],
                )
            }
            (
                GuestState::AwaitingReveal {
                    commitment: c,
                    nonce,
                },
                IntroductionEvent::Received(IntroductionPayload::Reveal { nonce: host }),
            ) => {
                check_nonce(&host)?;
                // The host fingerprint here is the one this side fetched, so
                // a substituted root fails this check unless the attacker
                // committed to it before seeing this side's nonce.
                let expected = commitment(
                    &self.peers.other,
                    &self.peers.other_fingerprint,
                    &self.peers.me,
                    host.as_slice(),
                );
                // The commitment and nonce are public, so a plain comparison is fine.
                if expected.as_slice() == c.as_slice() {
                    let shown = code(&self.peers, host.as_slice(), nonce.as_slice())?;
                    (
                        GuestState::AwaitingDecision,
                        vec![IntroductionEffect::ShowCode(shown)],
                    )
                } else {
                    let reason = "the reveal does not match the commitment: \
                        the network may be interfering";
                    (
                        GuestState::Done(Outcome::Declined(reason.into())),
                        vec![IntroductionEffect::Send(IntroductionPayload::Reject {
                            reason: reason.into(),
                        })],
                    )
                }
            }
            (GuestState::AwaitingDecision, IntroductionEvent::Decided(true)) => (
                GuestState::Done(Outcome::Confirmed),
                vec![IntroductionEffect::Pin(self.peers.other_anchor())],
            ),
            (GuestState::AwaitingDecision, IntroductionEvent::Decided(false)) => (
                GuestState::Done(Outcome::Declined("the codes did not match".into())),
                vec![IntroductionEffect::Send(IntroductionPayload::Reject {
                    reason: "the codes did not match".into(),
                })],
            ),
            (state, event) => {
                self.state = state;
                return Err(Error::Protocol(format!(
                    "introduction guest in {} cannot handle {event:?}",
                    self.state_name()
                )));
            }
        };
        self.state = next;
        Ok((self, effects))
    }

    fn is_terminal(&self) -> bool {
        matches!(self.state, GuestState::Done(_))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALICE: &str = "did:plc:alice";
    const BOB: &str = "did:plc:bob";
    const FP_A: &str = "aa";
    const FP_B: &str = "bb";

    fn peers(me: &str, my_fp: &str, other: &str, other_fp: &str) -> Peers {
        Peers {
            me: me.into(),
            my_fingerprint: my_fp.into(),
            other: other.into(),
            other_fingerprint: other_fp.into(),
        }
    }

    fn sent(effects: &[IntroductionEffect]) -> IntroductionPayload {
        effects
            .iter()
            .find_map(|e| match e {
                IntroductionEffect::Send(p) => Some(p.clone()),
                _ => None,
            })
            .expect("a message to send")
    }

    fn shown(effects: &[IntroductionEffect]) -> Option<String> {
        effects.iter().find_map(|e| match e {
            IntroductionEffect::ShowCode(c) => Some(c.clone()),
            _ => None,
        })
    }

    /// Runs the exchange with what each side fetched for the other's root.
    fn exchange(
        guest_sees_host: &str,
        host_sees_guest: &str,
    ) -> (Host, Guest, Option<String>, Option<String>) {
        let host = Host::new(peers(ALICE, FP_A, BOB, host_sees_guest)).unwrap();
        let guest = Guest::new(peers(BOB, FP_B, ALICE, guest_sees_host)).unwrap();
        let (host, e) = host.handle(IntroductionEvent::Begin).unwrap();
        let (guest, e) = guest.handle(IntroductionEvent::Received(sent(&e))).unwrap();
        let (host, he) = host.handle(IntroductionEvent::Received(sent(&e))).unwrap();
        let host_code = shown(&he);
        let (guest, ge) = guest
            .handle(IntroductionEvent::Received(sent(&he)))
            .unwrap();
        (host, guest, host_code, shown(&ge))
    }

    #[test]
    fn roles_follow_did_order() {
        assert_eq!(
            IntroductionRole::for_pair(ALICE, BOB).unwrap(),
            IntroductionRole::Host
        );
        assert_eq!(
            IntroductionRole::for_pair(BOB, ALICE).unwrap(),
            IntroductionRole::Guest
        );
        assert!(IntroductionRole::for_pair(ALICE, ALICE).is_err());
        assert!(Host::new(peers(BOB, FP_B, ALICE, FP_A)).is_err());
        assert!(Guest::new(peers(ALICE, FP_A, BOB, FP_B)).is_err());
        assert_eq!(
            session_id(ALICE, BOB).unwrap(),
            session_id(BOB, ALICE).unwrap()
        );
    }

    #[test]
    fn honest_sides_show_the_same_code_and_pin_each_other() {
        let (host, guest, hc, gc) = exchange(FP_A, FP_B);
        let hc = hc.unwrap();
        assert_eq!(Some(hc.clone()), gc);
        assert_eq!(hc.len(), 7);
        let (host, e) = host.handle(IntroductionEvent::Decided(true)).unwrap();
        assert_eq!(
            e,
            vec![IntroductionEffect::Pin(TrustAnchor {
                did: BOB.into(),
                fingerprint: FP_B.into()
            })]
        );
        assert_eq!(host.outcome(), Outcome::Confirmed);
        let (guest, e) = guest.handle(IntroductionEvent::Decided(true)).unwrap();
        assert_eq!(
            e,
            vec![IntroductionEffect::Pin(TrustAnchor {
                did: ALICE.into(),
                fingerprint: FP_A.into()
            })]
        );
        assert!(guest.is_terminal());
    }

    #[test]
    fn a_root_substituted_for_the_guest_fails_the_commitment() {
        // The network served Bob "mallory" as Alice's root; Alice commits to
        // her real one, so her reveal cannot open it for Bob.
        let host = Host::new(peers(ALICE, FP_A, BOB, FP_B)).unwrap();
        let guest = Guest::new(peers(BOB, FP_B, ALICE, "mallory")).unwrap();
        let (host, e) = host.handle(IntroductionEvent::Begin).unwrap();
        let (guest, e) = guest.handle(IntroductionEvent::Received(sent(&e))).unwrap();
        let (_, he) = host.handle(IntroductionEvent::Received(sent(&e))).unwrap();
        let (guest, ge) = guest
            .handle(IntroductionEvent::Received(sent(&he)))
            .unwrap();
        assert!(shown(&ge).is_none());
        assert!(matches!(guest.outcome(), Outcome::Declined(_)));
        assert!(matches!(sent(&ge), IntroductionPayload::Reject { .. }));
    }

    #[test]
    fn an_attacker_committing_to_its_own_root_gets_a_different_code() {
        // Mallory plays host to Bob with her own root, committed honestly.
        let mallory = Host::new(peers(ALICE, "mallory", BOB, FP_B)).unwrap();
        let guest = Guest::new(peers(BOB, FP_B, ALICE, "mallory")).unwrap();
        let (mallory, e) = mallory.handle(IntroductionEvent::Begin).unwrap();
        let (guest, e) = guest.handle(IntroductionEvent::Received(sent(&e))).unwrap();
        let (_, me) = mallory
            .handle(IntroductionEvent::Received(sent(&e)))
            .unwrap();
        let (_, ge) = guest
            .handle(IntroductionEvent::Received(sent(&me)))
            .unwrap();
        let bob_code = shown(&ge).unwrap();
        // Alice, the real host, runs her own exchange with Mallory as guest.
        let (_, _, alice_code, _) = exchange(FP_A, FP_B);
        // The codes cover different roots and fresh nonces.
        assert_ne!(Some(bob_code), alice_code);
    }

    #[test]
    fn mismatched_codes_pin_nothing() {
        let (host, guest, _, _) = exchange(FP_A, FP_B);
        let (host, e) = host.handle(IntroductionEvent::Decided(false)).unwrap();
        assert!(!e.iter().any(|e| matches!(e, IntroductionEffect::Pin(_))));
        assert!(matches!(host.outcome(), Outcome::Declined(_)));
        let (guest, e) = guest.handle(IntroductionEvent::Decided(false)).unwrap();
        assert!(!e.iter().any(|e| matches!(e, IntroductionEffect::Pin(_))));
        assert!(guest.is_terminal());
    }

    #[test]
    fn out_of_order_and_foreign_messages_are_refused() {
        let guest = Guest::new(peers(BOB, FP_B, ALICE, FP_A)).unwrap();
        assert!(
            guest
                .handle(IntroductionEvent::Received(IntroductionPayload::Reveal {
                    nonce: Bytes::from(vec![0; 32])
                }))
                .is_err()
        );
        let guest = Guest::new(peers(BOB, FP_B, ALICE, FP_A)).unwrap();
        assert!(
            guest
                .handle(IntroductionEvent::Received(IntroductionPayload::Commit {
                    host_did: "did:plc:carol".into(),
                    guest_did: BOB.into(),
                    commitment: Bytes::from(vec![0; 32]),
                }))
                .is_err()
        );
        let host = Host::new(peers(ALICE, FP_A, BOB, FP_B)).unwrap();
        assert!(host.handle(IntroductionEvent::Decided(true)).is_err());
        let host = Host::new(peers(ALICE, FP_A, BOB, FP_B)).unwrap();
        let (host, _) = host.handle(IntroductionEvent::Begin).unwrap();
        assert!(
            host.handle(IntroductionEvent::Received(IntroductionPayload::Nonce {
                nonce: Bytes::from(vec![0; 3])
            }))
            .is_err()
        );
    }

    #[test]
    fn a_reject_ends_either_side_without_pinning() {
        let guest = Guest::new(peers(BOB, FP_B, ALICE, FP_A)).unwrap();
        let (guest, e) = guest
            .handle(IntroductionEvent::Received(IntroductionPayload::Reject {
                reason: "no".into(),
            }))
            .unwrap();
        assert_eq!(e, Vec::<IntroductionEffect>::new());
        assert!(matches!(guest.outcome(), Outcome::Declined(_)));
    }
}
