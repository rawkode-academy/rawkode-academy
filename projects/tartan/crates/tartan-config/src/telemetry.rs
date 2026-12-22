//! The deployment's `telemetry` block: how the forge signs in to an OpenTelemetry collector that
//! asks who is sending. Where the collector is, and in which protocol, stays in the standard
//! `OTEL_EXPORTER_OTLP_*` variables.
//!
//! ```cue
//! telemetry: {
//!     audience: "https://telemetry.example.com"
//!     identity: {kind: "file", path: "/var/run/secrets/telemetry/token"}
//! }
//! ```

use serde_json::Value;

use crate::ci_deployment::{
    parse_non_empty_token, parse_oidc_provider, refuse_secret_fields, required_field,
};
use crate::deployment::{DeploymentError, OidcTokenProviderConfig};

/// `telemetry`: the OIDC token the forge sends its metrics and traces with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TelemetryAuthConfig {
    /// The token's audience.
    pub audience: String,
    /// Where the token comes from.
    pub identity: OidcTokenProviderConfig,
}

/// Parses the deployment's `telemetry` block.
pub(crate) fn parse_telemetry(value: Value) -> Result<TelemetryAuthConfig, DeploymentError> {
    let Value::Object(mut fields) = value else {
        return Err(DeploymentError::Invalid(format!(
            "telemetry is {value}, not a struct"
        )));
    };
    refuse_secret_fields("telemetry", &fields)?;
    let audience = parse_non_empty_token(
        "telemetry.audience",
        required_field(&mut fields, "telemetry", "audience")?,
    )?;
    let identity = parse_oidc_provider(
        "telemetry.identity",
        required_field(&mut fields, "telemetry", "identity")?,
    )?;
    if let Some(key) = fields.keys().next() {
        return Err(DeploymentError::Invalid(format!(
            "telemetry.{key} is not a setting: telemetry has audience and identity"
        )));
    }
    Ok(TelemetryAuthConfig { audience, identity })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn parses_an_audience_and_a_token_source() {
        assert_eq!(
            parse_telemetry(json!({
                "audience": "https://telemetry.example.com",
                "identity": {"kind": "file", "path": "/var/run/token"},
            }))
            .expect("valid"),
            TelemetryAuthConfig {
                audience: "https://telemetry.example.com".into(),
                identity: OidcTokenProviderConfig::File {
                    path: "/var/run/token".into()
                },
            }
        );
    }

    #[test]
    fn refuses_what_it_does_not_know() {
        let refused = |value: Value| parse_telemetry(value).expect_err("refused").to_string();
        let identity = json!({"kind": "file", "path": "/var/run/token"});
        assert!(refused(json!({"identity": identity})).contains("telemetry.audience is required"));
        assert!(refused(json!({"audience": "a"})).contains("telemetry.identity is required"));
        assert!(
            refused(json!({"audience": "a", "identity": identity, "endpoint": "b"}))
                .contains("telemetry.endpoint is not a setting")
        );
        assert!(
            refused(json!({"audience": "a", "identity": identity, "token": "b"}))
                .contains("literal secrets are forbidden")
        );
    }
}
