//! Signs the forge in to its OpenTelemetry collector (`telemetry:` in the deployment
//! configuration) with a short-lived OIDC token, renewed for as long as the forge runs.

use std::sync::Arc;
use std::time::Duration;

use tartan_forge::Clock;
use tartan_forge::oidc_source::{OidcToken, OidcTokenSource};

/// Wait after a token could not be had.
const RETRY: Duration = Duration::from_secs(30);
/// Wait when a token does not say when it expires.
const UNKNOWN_LIFETIME: Duration = Duration::from_secs(300);

/// Fetches a token for `audience`, exports telemetry with it, and fetches the next one halfway
/// through its life. Never returns.
pub async fn keep_signed_in(
    source: Arc<dyn OidcTokenSource>,
    audience: String,
    clock: Arc<dyn Clock>,
) {
    loop {
        let result = source.fetch_token(&audience).await.and_then(|token| {
            tartan_telemetry::set_bearer_token(&token.token)?;
            Ok(renew_after(&token, clock.now_ms()))
        });
        let wait = result.unwrap_or_else(|error| {
            tracing::warn!(
                error = format!("{error:#}"),
                source = source.kind(),
                "no token for the telemetry collector"
            );
            RETRY
        });
        tokio::time::sleep(wait).await;
    }
}

fn renew_after(token: &OidcToken, now_ms: i64) -> Duration {
    match token.expires_at_ms {
        None => UNKNOWN_LIFETIME,
        Some(expires) => {
            Duration::from_millis(u64::try_from((expires - now_ms) / 2).unwrap_or(0)).max(RETRY)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renews_halfway_and_never_spins() {
        let token = |expires_at_ms| OidcToken {
            token: "t".into(),
            expires_at_ms,
        };
        assert_eq!(
            renew_after(&token(Some(301_000)), 1_000),
            Duration::from_secs(150)
        );
        assert_eq!(renew_after(&token(Some(0)), 1_000), RETRY);
        assert_eq!(renew_after(&token(None), 1_000), UNKNOWN_LIFETIME);
    }
}
