//! Device pairing over iroh.
//!
//! The pairing protocol itself is the pure state machines in
//! [`dern_core::pairing`]. This crate supplies:
//!
//! * [`PairingChannel`]: a message pipe, with an iroh QUIC implementation
//!   ([`IrohChannel`]) and an in-memory one ([`MemoryChannel`]).
//! * [`SponsorHooks`] and [`JoinerHooks`]: what each side does with the
//!   effects its machine emits (ask the user, publish, persist).
//! * [`drive_sponsor`] and [`drive_joiner`]: generic drivers that run a
//!   machine to completion over any channel.
//! * [`PairingTicket`] and [`JoinerListener`]: the QR/text ticket and the
//!   listening endpoint for the new device.
//!
//! iroh authenticates peers with Ed25519 and negotiates TLS with classical key
//! exchange by default. Dern does not rely on either: every pairing message
//! is authenticated with an HMAC keyed by the ticket's secret, and the
//! account keys travel sealed with X-Wing, so pairing stays post-quantum
//! secure whatever the transport.

mod channel;
mod driver;
mod ticket;

pub use channel::{IrohChannel, MemoryChannel, PairingChannel};
pub use driver::{JoinerHooks, SponsorHooks, drive_joiner, drive_sponsor};
pub use ticket::{JoinerListener, PairingTicket, RelayChoice, connect_to_joiner};

/// ALPN of the Dern pairing protocol.
pub const ALPN: &[u8] = b"rawkode.academy/dern/pair/1";
