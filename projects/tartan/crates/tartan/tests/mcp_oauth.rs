//! MCP OAuth over HTTP: consent creates an MCP session whose secret is the refresh token, a
//! refresh keeps the connector working after its access token expires, and ending the session
//! from the session list disconnects it.
//!
//! Needs a Rivet engine binary: set `RIVET_ENGINE_BINARY_PATH` (see `scripts/e2e.sh`).

mod common;

use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::Value;
use sha2::{Digest, Sha256};
use tartan_config::deployment::Readers;
use tartan_forge::identity_handle;
use tartan_identity_api::{MCP_SESSION_PREFIX, SignInOidc};

use common::{Forge, PROVIDER, browser};

const ORIGIN: &str = "https://forge.example";
const CALLBACK: &str = "https://client.example/callback";
const COOKIE: &str = "__Host-tartan_session";
const EXCHANGE: &str = "urn:ietf:params:oauth:grant-type:token-exchange";
const ACCESS: &str = "urn:ietf:params:oauth:token-type:access_token";

async fn token(base: &str, form: &[(&str, &str)]) -> (u16, Value) {
    let response = browser()
        .post(format!("{base}/-/oauth/token"))
        .form(form)
        .send()
        .await
        .expect("the token endpoint answers");
    let status = response.status().as_u16();
    (status, response.json().await.expect("JSON"))
}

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

    // The person allows the client.
    let verifier = URL_SAFE_NO_PAD.encode([9_u8; 32]);
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let resource = format!("{ORIGIN}/mcp");
    let query = [
        ("client_id", "tartan-mcp"),
        ("redirect_uri", CALLBACK),
        ("resource", resource.as_str()),
        ("response_type", "code"),
        ("code_challenge", challenge.as_str()),
        ("code_challenge_method", "S256"),
        ("state", "xyz"),
        ("scope", "repo:read repo:write"),
    ];
    let page = browser()
        .get(format!("{base}/-/oauth/authorize"))
        .query(&query)
        .header("cookie", &cookie)
        .send()
        .await
        .expect("consent");
    assert_eq!(page.status(), 200);
    let allowed = browser()
        .post(format!("{base}/-/oauth/authorize"))
        .query(&query)
        .header("cookie", &cookie)
        .header("origin", ORIGIN)
        .form(&[("decision", "allow")])
        .send()
        .await
        .expect("approve");
    assert!(allowed.status().is_redirection(), "{}", allowed.status());
    let location = reqwest::Url::parse(allowed.headers()["location"].to_str().expect("a location"))
        .expect("a URL");
    let code = location
        .query_pairs()
        .find(|(name, _)| name == "code")
        .expect("a code")
        .1
        .into_owned();

    // Redeeming the code answers an access token and a refresh token.
    let (status, issued) = token(
        &base,
        &[
            ("grant_type", "authorization_code"),
            ("client_id", "tartan-mcp"),
            ("code", &code),
            ("code_verifier", &verifier),
            ("redirect_uri", CALLBACK),
            ("resource", &resource),
        ],
    )
    .await;
    assert_eq!(status, 200, "{issued}");
    let access = issued["access_token"].as_str().expect("access").to_owned();
    let refresh_token = issued["refresh_token"]
        .as_str()
        .expect("a refresh token")
        .to_owned();
    assert!(refresh_token.starts_with(MCP_SESSION_PREFIX));
    assert_eq!(issued["scope"], "repo:read repo:write");
    assert!(live(&base, &access).await);

    // The connector is listed among the person's sessions.
    let sessions: Value = browser()
        .get(format!("{base}/-/api/sessions"))
        .header("cookie", &cookie)
        .send()
        .await
        .expect("sessions")
        .json()
        .await
        .expect("JSON");
    let connector = sessions
        .as_array()
        .expect("a list")
        .iter()
        .find(|session| session["kind"] == "mcp")
        .unwrap_or_else(|| panic!("no MCP session: {sessions}"))
        .clone();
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

    // Ending its session disconnects it.
    let ended = browser()
        .delete(format!(
            "{base}/-/api/sessions/{}",
            connector["id"].as_str().expect("an id")
        ))
        .header("cookie", &cookie)
        .header("origin", ORIGIN)
        .send()
        .await
        .expect("end");
    assert_eq!(ended.status(), 204);
    assert!(!live(&base, &access).await);
    assert_eq!(
        refresh(&base, &refresh_token).await.1["error"],
        "invalid_grant"
    );

    forge.stop().await;
}
