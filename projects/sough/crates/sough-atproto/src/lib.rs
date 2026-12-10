//! `ATProto` adapter for Sough: OAuth (`PAR` + `PKCE` + `DPoP`), DID/handle
//! resolution, personal space sync (`academy.rawkode.sough.library`), and
//! SSRF-hardened RSS/podcast HTTP fetching.

pub mod endpoint;
pub mod fetcher;
pub mod identity;
pub mod oauth;
pub mod space;
pub mod xrpc;

pub use fetcher::HttpFeedFetcher;
pub use identity::{DidResolver, PlcResolver, resolve_identity, validate_did, validate_handle};
pub use oauth::{
    Authorization, GrantSink, Loopback, ManualCallback, OAuthGrant, authorize,
    validate_manual_callback_url,
};
pub use space::AtprotoSpaceTransport;
pub use xrpc::{Session, Xrpc};
