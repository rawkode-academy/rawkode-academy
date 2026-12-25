//! MCP OAuth over HTTP: consent creates an MCP session whose secret is the refresh token, a
//! refresh keeps the connector working after its access token expires, and ending the session
//! from the session list disconnects it.
//!
//! Needs a Rivet engine binary: set `RIVET_ENGINE_BINARY_PATH` (see `scripts/e2e.sh`).

mod common;

use std::time::Duration;

use serde_json::Value;
use tartan_config::deployment::Readers;
use tartan_forge::identity_handle;
use tartan_identity_api::{MCP_SESSION_PREFIX, SignInOidc};

use common::mcp::{self, COOKIE, ORIGIN, token};
use common::{Forge, PROVIDER, browser};

const EXCHANGE: &str = "urn:ietf:params:oauth:grant-type:token-exchange";
const ACCESS: &str = "urn:ietf:params:oauth:token-type:access_token";

/// Whether `access` is a live MCP access token: the token exchange accepts it.
async fn live(base: &str, access: &str) -> bool {
    let resource = format!("{ORIGIN}/-/oauth/api");
    let (_, answer) = token(
        base,
        &[
            ("grant_type", EXCHANGE),
            ("resource", &resource),
            ("subject_token_type", ACCESS),
            ("subject_token", access),
        ],
    )
    .await;
    answer["access_token"].is_string()
}

async fn refresh(base: &str, refresh_token: &str) -> (u16, Value) {
    token(
        base,
        &[
            ("grant_type", "refresh_token"),
            ("client_id", "tartan-mcp"),
            ("refresh_token", refresh_token),
        ],
    )
    .await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn mcp_connector_stays_connected_until_its_session_ends() {
    let forge = Forge::start_with_host(
        "mcp-oauth",
        Readers::default(),
        tartan_forge::IdentityLimits::default(),
        None,
        Some(ORIGIN),
    )
    .await;
    let base = forge.base.clone();

    // The owner signs in to the forge in a browser.
    let signed_in = identity_handle(&forge.client)
        .expect("identity")
        .send(SignInOidc {
            provider: PROVIDER.to_owned(),
            subject: "alice".to_owned(),
            name: None,
            email: None,
            username: None,
            device: Some("Firefox".to_owned()),
        })
        .await
        .expect("signed in");
    let cookie = format!("{COOKIE}={}", signed_in.session.secret);

    // The client registers, and advertises refreshing.
    let metadata: Value = browser()
        .get(format!("{base}/.well-known/oauth-authorization-server"))
        .send()
        .await
        .expect("metadata")
        .json()
        .await
        .expect("JSON");
    assert!(
        metadata["grant_types_supported"]
            .as_array()
            .expect("grant types")
            .iter()
            .any(|grant| grant == "refresh_token"),
        "{metadata}"
    );

    let issued = mcp::authorize(&base, &cookie, "repo:read repo:write").await;
    let access = issued["access_token"].as_str().expect("access").to_owned();
    let refresh_token = issued["refresh_token"]
        .as_str()
        .expect("a refresh token")
        .to_owned();
    assert!(refresh_token.starts_with(MCP_SESSION_PREFIX));
    assert_eq!(issued["scope"], "repo:read repo:write");
    assert!(live(&base, &access).await);

    // Two connections can share a grant, but their reported clients must not.
    let initialize = async |name: &str| {
        let response = browser()
            .post(format!("{base}/mcp"))
            .bearer_auth(&access)
            .json(
                &serde_json::json!({"jsonrpc":"2.0","id":1,"method":"initialize",
                "params":{"clientInfo":{"name":name,"version":"1.2.3"}}}),
            )
            .send()
            .await
            .expect("initialize");
        assert!(response.status().is_success());
        response.headers().get("mcp-session-id").cloned()
    };
    let one = initialize("codex").await;
    let two = initialize("cursor").await;
    if std::env::var("TARTAN_AGENT_NOTES").as_deref() == Ok("1") {
        assert_ne!(
            one.expect("first connection"),
            two.expect("second connection")
        );
    } else {
        assert!(one.is_none() && two.is_none());
    }
    assert!(initialize("token:tartan-mcp").await.is_none());

    let connector = mcp::connector(&base, &cookie).await;
    assert_eq!(connector["device"], "MCP connector (client.example)");

    // Hours later the access token has expired, as one lost on a restart would be; the
    // refresh token still answers a new one, and itself again.
    forge.clock.advance(Duration::from_secs(3 * 3600));
    assert!(!live(&base, &access).await);
    let (status, refreshed) = refresh(&base, &refresh_token).await;
    assert_eq!(status, 200, "{refreshed}");
    assert_eq!(refreshed["refresh_token"], refresh_token.as_str());
    assert_eq!(refreshed["scope"], "repo:read repo:write");
    let access = refreshed["access_token"]
        .as_str()
        .expect("access")
        .to_owned();
    assert!(live(&base, &access).await);

    // A refresh may narrow the scope.
    let (status, narrowed) = token(
        &base,
        &[
            ("grant_type", "refresh_token"),
            ("client_id", "tartan-mcp"),
            ("refresh_token", &refresh_token),
            ("scope", "repo:read"),
        ],
    )
    .await;
    assert_eq!(status, 200, "{narrowed}");
    assert_eq!(narrowed["scope"], "repo:read");

    // A wrong client or an unknown refresh token is refused.
    let (_, refused) = token(
        &base,
        &[
            ("grant_type", "refresh_token"),
            ("client_id", "other"),
            ("refresh_token", &refresh_token),
        ],
    )
    .await;
    assert_eq!(refused["error"], "invalid_grant");
    let unknown = format!("{MCP_SESSION_PREFIX}{}", "a".repeat(43));
    assert_eq!(refresh(&base, &unknown).await.1["error"], "invalid_grant");

    // The refresh token is never a bearer credential.
    let me = browser()
        .get(format!("{base}/-/api/me"))
        .bearer_auth(&refresh_token)
        .send()
        .await
        .expect("me");
    let status = me.status();
    let me: Value = me.json().await.unwrap_or_default();
    assert!(
        status != 200 || me["account"] != signed_in.session.account.as_str(),
        "{me}"
    );

    mcp::disconnect(&base, &cookie, &connector).await;
    assert!(!live(&base, &access).await);
    assert_eq!(
        refresh(&base, &refresh_token).await.1["error"],
        "invalid_grant"
    );

    forge.stop().await;
}
