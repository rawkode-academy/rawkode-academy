//! Native Namespace Compute runner backend and pluggable OIDC token exchange for Tartan CI.
//!
//! - [`NamespaceAuth`]: exchanges short-lived workload OIDC JWTs from any [`tartan_forge::oidc_source::OidcTokenSource`]
//!   (`fly`, `file`, `http`, `self_issuer`) at Namespace IAM
//!   (`namespace.cloud.iam.v1beta.TokenService/IssueTenantTokenWithOIDC`), caches the short-lived
//!   Namespace tenant Bearer token strictly in memory behind a single-flight mutex with proactive
//!   expiry refresh, and supports dev-only static tokens.
//! - [`NamespaceRunnerBackend`]: implements [`tartan_forge::ci::RunnerBackend`] against Namespace
//!   Compute (`ComputeService` and `CommandService`) over HTTPS Connect/JSON with digest-pinned
//!   images, block-by-default egress allowlisting, no writable shared cache volumes, no secrets in
//!   container env, and bounded (`<= 1 MiB`) bootstrap report observation.

pub mod auth;
pub mod backend;
pub mod wire;

pub use auth::NamespaceAuth;
pub use backend::{NamespaceBackendOptions, NamespaceRunnerBackend};
pub use wire::{
    InstanceShape, LABEL_ATTEMPT_ID, LABEL_FORGE_ID, LABEL_MANAGED, LABEL_POOL, LABEL_REPO_ID,
    LABEL_RUN_ID,
};
