//! The Tartan forge's HTTP gateway, its CUE registry and the module sync that fills it.
//!
//! - `/-/api/…`: the forge API (the tree of groups and repositories, placements, subscribers, packages, listing
//!   and calling a repository's extensions, and the caller's own account), behind
//!   [`access::authenticate`].
//! - `/-/api/tree/<repo path>/-/code/…`: the repository's files, history and diffs, read
//!   from the Git host's browsing API ([`code_routes`]).
//! - `/-/auth/…`: ATProto OAuth sign-in ([`auth`]), and `tt`'s client metadata and CLI
//!   hand-off ([`cli_auth`]).
//! - `/-/hooks/git-host`: ref events from the Git host, signed with the shared webhook secret.
//! - `<path>.git/…`, and Git's requests at `<path>/…`: Git smart HTTP for the repository at
//!   `<path>`, forwarded to its location on the Git host ([`git_proxy`]).
//! - `/v2/…`: the forge's read-only CUE registry ([`registry`]), filled at startup by
//!   [`sync::sync_modules`] from the modules the deployment configuration lists.
//!
//! Each gateway process also runs the [`jetstream`] task, which turns Jetstream events into
//! identity refreshes and signature re-proofs.

// Use the integration harness from the in-crate webhook test without exposing a callback
// transport override on the gateway's public API.
#[cfg(all(test, feature = "dev-identity"))]
extern crate self as tartan;

pub mod access;
mod account_routes;
mod activity_routes;
mod api_error;
pub mod auth;
pub mod branch_updates;
pub mod ci_oidc;
mod ci_routes;
pub mod ci_runtime;
pub mod ci_sweeper;
pub mod cli_auth;
pub mod client_ip;
mod code_routes;
mod crawlers;
pub mod engine_pool;
pub mod extension_files;
mod extension_routes;
mod gateway;
mod git_proxy;
mod git_sign_in;
mod http_metrics;
pub mod import;
mod issue_references;
pub mod jetstream;
mod mcp_oauth;
mod mcp_server;
pub mod measured_store;
mod move_routes;
mod node_moves;
mod notification_routes;
pub mod oidc;
mod people_routes;
mod project_routes;
pub mod prometheus;
mod pull_routes;
mod push;
mod push_gate;
pub mod registry;
mod registry_images;
pub mod remotes;
mod repo_rights;
pub mod secrets;
pub mod settings;
mod signature_routes;
pub mod sync;
pub mod telemetry_auth;
mod tree;
pub mod tree_routes;
mod web;

pub use crate::access::{Access, AccessConfig, Principal, Rights};
pub use crate::api_error::ApiError;
pub use crate::ci_oidc::CiSelfIssuerPublic;
pub use crate::gateway::{GatewayState, router};
pub use crate::mcp_server::webhooks::spawn_mcp_webhooks;
pub use crate::registry::RegistryStore;
pub use crate::repo_rights::Reach;
pub use crate::sync::{Problem, SyncReport, SyncTargets, sync_modules};
pub use crate::tree::Tree;
