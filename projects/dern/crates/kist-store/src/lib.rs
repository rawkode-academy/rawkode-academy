//! Encrypted local state for Kist.
//!
//! * [`Keyring`]: the device's secrets (identity, database key, PDS session
//!   credentials) in one file, sealed by a [`KeyProtector`].
//! * [`TursoTrustStore`]: the [`kist_core::ports::TrustStore`] on a Turso
//!   database encrypted at rest with AEGIS-256 under a random key held in
//!   the keyring.

mod keyring;
mod trust;

pub use keyring::{KeyProtector, Keyring, KeyringContents, PassphraseProtector, SessionConfig};
pub use trust::TursoTrustStore;
