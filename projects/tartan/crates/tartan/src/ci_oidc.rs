//! Public unauthenticated OIDC discovery and JWKS routes for Tartan's CI `self_issuer` workload
//! identity provider:
//!
//! - `GET /.well-known/openid-configuration`
//! - `GET /-/oidc/jwks.json`
//!
//! Only the public discovery document and public JWK coordinates (`kty`, `crv`, `alg`, `use`,
//! `kid`, `x`, `y`) are stored here; the private ES256 signing key stays strictly in memory inside
//! [`SelfIssuerOidcSource`] and is never exposed or logged.

use axum::extract::State;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde_json::Value;
use tartan_forge::oidc_source::SelfIssuerOidcSource;

use crate::gateway::GatewayState;

/// Public OIDC discovery path for `self_issuer` workload identity federation.
pub const CI_OIDC_DISCOVERY_PATH: &str = "/.well-known/openid-configuration";
/// Public JWKS path for `self_issuer` workload identity federation.
pub const CI_OIDC_JWKS_PATH: &str = "/-/oidc/jwks.json";

/// Public-only OIDC discovery and JWKS documents served by the Tartan gateway when
/// `ci.backend.namespace.auth.provider.kind == "self_issuer"`.
#[derive(Clone, Debug)]
pub struct CiSelfIssuerPublic {
    openid_configuration: Value,
    public_jwks: Value,
}

impl CiSelfIssuerPublic {
    /// Extracts the public discovery and public JWKS documents from a [`SelfIssuerOidcSource`].
    pub fn from_source(source: &SelfIssuerOidcSource) -> Self {
        Self {
            openid_configuration: source.openid_configuration(CI_OIDC_JWKS_PATH),
            public_jwks: source.public_jwks(),
        }
    }

    /// Returns the public OpenID Connect discovery document.
    pub fn openid_configuration(&self) -> &Value {
        &self.openid_configuration
    }

    /// Returns the public JWKS document (`{"keys": [...]}` — never contains private `d`).
    pub fn public_jwks(&self) -> &Value {
        &self.public_jwks
    }
}

/// Public unauthenticated CI `self_issuer` discovery and JWKS routes.
pub(crate) fn routes() -> Router<GatewayState> {
    Router::new()
        .route(CI_OIDC_DISCOVERY_PATH, get(openid_configuration))
        .route(CI_OIDC_JWKS_PATH, get(jwks))
}

async fn openid_configuration(State(state): State<GatewayState>) -> Response {
    let Some(issuer) = &state.ci_self_issuer else {
        return StatusCode::NOT_FOUND.into_response();
    };
    json_cacheable(issuer.openid_configuration().clone())
}

async fn jwks(State(state): State<GatewayState>) -> Response {
    let Some(issuer) = &state.ci_self_issuer else {
        return StatusCode::NOT_FOUND.into_response();
    };
    json_cacheable(issuer.public_jwks().clone())
}

fn json_cacheable(value: Value) -> Response {
    let mut response = Json(value).into_response();
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=300"),
    );
    response
}
