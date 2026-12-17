//! atproto adapter for Dern.
//!
//! Implements Dern's network ports against a real PDS:
//!
//! * [`Session`]: a session with the signed-in account's PDS, by OAuth
//!   ([`oauth`]) or, on test networks, by account password.
//! * [`DidResolver`]: DID → PDS endpoint and verified handles, with
//!   [`PlcResolver`] for `did:plc` and `did:web`.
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
mod endpoint;
mod identity;
mod network;
pub mod oauth;
pub mod stream;
mod xrpc;

pub use credential::SpaceCredentials;
pub use endpoint::{checked_base_url, checked_endpoint, is_loopback_http, public_http_client};
pub use identity::{
    DidResolver, PlcResolver, parse_dns_anchor_txt, resolve_dns_anchor, resolve_dns_anchor_at,
    resolve_handle_dns, resolve_handle_dns_at, resolve_identity, validate_did, validate_handle,
};
pub use network::{AtprotoNetwork, PdsPurgePlan, PdsPurgeReport};
pub use stream::{EventStream, RepoEvent, StreamConfig};
pub use xrpc::{Session, Xrpc, pds_from_did_doc};
