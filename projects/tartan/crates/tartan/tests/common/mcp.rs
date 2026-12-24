//! A browser and public MCP client completing the forge's OAuth flow over HTTP.

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::browser;

pub const ORIGIN: &str = "https://forge.example";
pub const CALLBACK: &str = "https://client.example/callback";
pub const COOKIE: &str = "__Host-tartan_session";

pub async fn token(base: &str, form: &[(&str, &str)]) -> (u16, Value) {
    let response = browser()
        .post(format!("{base}/-/oauth/token"))
        .form(form)
        .send()
        .await
        .expect("the token endpoint answers");
    let status = response.status().as_u16();
    (status, response.json().await.expect("JSON"))
}

pub async fn authorize(base: &str, cookie: &str, scope: &str) -> Value {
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
        ("scope", scope),
    ];
    let page = browser()
        .get(format!("{base}/-/oauth/authorize"))
        .query(&query)
        .header("cookie", cookie)
        .send()
        .await
        .expect("consent");
    assert_eq!(page.status(), 200);
    let allowed = browser()
        .post(format!("{base}/-/oauth/authorize"))
        .query(&query)
        .header("cookie", cookie)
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
        base,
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
    issued
}

pub async fn connector(base: &str, cookie: &str) -> Value {
    // The connector is listed among the person's sessions.
    let sessions: Value = browser()
        .get(format!("{base}/-/api/sessions"))
        .header("cookie", cookie)
        .send()
        .await
        .expect("sessions")
        .json()
        .await
        .expect("JSON");
    sessions
        .as_array()
        .expect("a list")
        .iter()
        .find(|session| session["kind"] == "mcp")
        .unwrap_or_else(|| panic!("no MCP session: {sessions}"))
        .clone()
}

pub async fn disconnect(base: &str, cookie: &str, connector: &Value) {
    // Ending its session disconnects it.
    let ended = browser()
        .delete(format!(
            "{base}/-/api/sessions/{}",
            connector["id"].as_str().expect("an id")
        ))
        .header("cookie", cookie)
        .header("origin", ORIGIN)
        .send()
        .await
        .expect("end");
    assert_eq!(ended.status(), 204);
}
