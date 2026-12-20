//! Device pairing through the account's PDS.
//!
//! The pairing protocol itself is the pure state machines in
//! [`dern_core::pairing`]. This crate supplies:
//!
//! * [`PairingChannel`]: a message pipe, with a mailbox implementation
//!   ([`MailboxChannel`]) over any [`PairingMailbox`] and an in-memory one
//!   ([`MemoryChannel`]).
//! * [`SponsorHooks`] and [`JoinerHooks`]: what each side does with the
//!   effects its machine emits (ask the user, publish, persist).
//! * [`drive_sponsor`] and [`drive_joiner`]: generic drivers that run a
//!   machine to completion over any channel.
//! * [`drive_introduction`]: runs a short-code introduction between two
//!   accounts ([`dern_core::introduction`]) through the host's mailbox.
//! * [`PairingTicket`]: the QR code or text that carries the pairing secret
//!   from one screen to the other. Either side can show it.
//!
//! Both devices are signed in to the same account, so they meet in a
//! private space on its PDS, named by a value derived from the secret. The
//! PDS sees that two devices paired and their public keys, which the new
//! certificate publishes anyway. It cannot read, forge or alter a message:
//! every message is AEAD-encrypted and authenticated under a key derived
//! from the ticket's secret, and the account keys never travel.
//!
//! [`PairingMailbox`]: dern_core::ports::PairingMailbox

mod channel;
mod driver;
mod introduction;
mod ticket;

pub use channel::{MailboxChannel, MemoryChannel, PairingChannel};
pub use driver::{JoinerHooks, SponsorHooks, drive_joiner, drive_sponsor};
pub use introduction::{IntroductionHooks, IntroductionTiming, drive_introduction};
pub use ticket::PairingTicket;
