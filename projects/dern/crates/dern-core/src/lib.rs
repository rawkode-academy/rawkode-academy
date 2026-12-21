//! Dern core: the domain model, cryptography, state machines and ports of an
//! end-to-end encrypted password and secrets manager that uses atproto spaces
//! as its sharing and sync layer.
//!
//! The crate is sans-IO. Everything that touches the network, the disk or the
//! clock is a trait in [`ports`], implemented by adapter crates:
//!
//! * `dern-atproto` implements [`ports::Directory`], [`ports::VaultTransport`]
//!   and [`ports::PairingMailbox`] against a PDS.
//! * `dern-store` implements [`ports::TrustStore`] on an encrypted Turso
//!   database.
//! * `dern-pairing` drives the [`pairing`] state machines through a
//!   [`ports::PairingMailbox`].
//!
//! Every multi-step protocol is a [`fsm::StateMachine`]: device pairing
//! ([`pairing`]), key rotation ([`rotation`]) and the local device lifecycle
//! ([`device`]). State machines are pure; drivers feed them events and execute
//! the effects they return.
//!
//! # Trust model
//!
//! Nothing a PDS returns is trusted. Every record is signed by a device key,
//! every device key is certified by the account's root key, and root keys are
//! pinned on first use. Secrets are encrypted before they leave the device.

pub mod audit_log;
pub mod blob;
pub mod bundle;
pub mod cert;
pub mod crypto;
pub mod device;
pub mod encoding;
pub mod engine;
pub mod env_policy;
pub mod error;
pub mod export_auth;
pub mod fsm;
pub mod generate;
pub mod identity;
pub mod introduction;
pub mod item;
pub mod keys;
pub mod membership;
pub mod nsid;
pub mod pairing;
pub mod passkey;
pub mod ports;
pub mod records;
pub mod recovery_prf;
pub mod rotation;
pub mod schema;
pub mod shamir;
pub mod totp;
pub mod travel;
pub mod vault;
pub mod view;
pub mod workload;

pub use error::{Error, Result};
