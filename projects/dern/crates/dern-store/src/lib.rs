//! Encrypted local state for Dern.
//!
//! * [`Keyring`]: the device's secrets (identity, database key, PDS session
//!   credentials) in one file, sealed by a [`KeyProtector`].
//! * [`TursoTrustStore`]: the [`dern_core::ports::TrustStore`] on a Turso
//!   database encrypted at rest with AEGIS-256 under a random key held in
//!   the keyring.

mod keyring;
mod trust;

pub use keyring::{
    AccountProfile, AnyProtector, DeviceKeyProtector, KeyProtector, Keyring, KeyringContents,
    OAuthSession, PassphraseProtector, SessionConfig, StoredSessionPolicy, StoredTrustedApp,
    open_keyring_bytes, sealed_scheme,
};
pub use trust::{TursoTrustStore, derive_column_key, open_column_blob, seal_column_blob};
