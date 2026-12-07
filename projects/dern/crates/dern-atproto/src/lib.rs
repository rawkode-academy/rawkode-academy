//! atproto adapter for Dern.
//!
//! Implements Dern's network ports against a real PDS:
//!
//! * [`Session`]: a password session with the signed-in account's PDS.
//! * [`DidResolver`]: DID → PDS endpoint, with [`PlcResolver`] for
//!   `did:plc` and `did:web`.
//! * [`SpaceCredentials`]: delegation tokens, space credentials and the
//!   RFC 9421 request signatures that bind them to a P-256 key, needed to
//!   read other members' repos in a space.
//! * [`AtprotoNetwork`], which implements [`dern_core::ports::Directory`],
//!   [`dern_core::ports::Publisher`] and [`dern_core::ports::VaultTransport`].
//!
//! atproto's own authentication (session JWTs, P-256 space credentials,
//! repo signatures) is classical cryptography. Dern does not rely on it for
//! confidentiality or integrity: every record is encrypted and signed with
//! post-quantum keys before it reaches this adapter.

mod credential;
mod identity;
mod network;
mod xrpc;

pub use credential::SpaceCredentials;
pub use identity::{DidResolver, PlcResolver};
pub use network::AtprotoNetwork;
pub use xrpc::{Session, Xrpc};
