//! Exercise the MCP client through the real Tartan API, Git proxy and repository actor.
mod common;

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use common::Forge;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{process::Stdio, sync::Arc};
use tartan_forge::WalgitClient;
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::Command,
};

async fn login(forge: &Forge, origin: &str, session: &str, scope: &str) -> String {
    let http = common::browser();
    let url = format!("{}/-/oauth/authorize", forge.base);
    let resource = format!("{origin}/mcp");
    let verifier = "a".repeat(43);
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let redirect = "https://client.example/callback";
    let register = async |callback: &str| {
        http.post(format!("{}/-/oauth/register", forge.base))
            .json(&json!({"redirect_uris":[callback],"token_endpoint_auth_method":"none"}))
            .send()
            .await
            .expect("register client")
    };
    assert_eq!(register("https://wrong.example/").await.status(), 400);
    // Every configured callback registers and is echoed back; a mixed set does not.
    let other = register("https://other.example/cb").await;
    assert_eq!(other.status(), 201);
    let other = other.json::<serde_json::Value>().await.expect("other");
    assert_eq!(other["redirect_uris"], json!(["https://other.example/cb"]));
    let mixed = http
        .post(format!("{}/-/oauth/register", forge.base))
        .json(&json!({"redirect_uris":["https://other.example/cb","https://wrong.example/"]}))
        .send()
        .await
        .expect("mixed registration");
    assert_eq!(mixed.status(), 400);
    let response = register(redirect).await;
    assert_eq!(response.status(), 201);
    let client = response
        .json::<serde_json::Value>()
        .await
        .expect("registration JSON");
    assert!(client.get("client_secret").is_none());
    let client_id = client["client_id"].as_str().expect("public client ID");
    let params = [
        ("client_id", client_id),
        ("redirect_uri", redirect),
        ("code_challenge", &challenge),
        ("code_challenge_method", "S256"),
        ("scope", scope),
        ("state", "example"),
        ("resource", &resource),
        ("response_type", "code"),
    ];
    let cookie = format!("__Host-tartan_session={session}");
    let mut wrong = params;
    wrong[1] = ("redirect_uri", "https://wrong.example/");
    assert_eq!(
        http.get(&url)
            .query(&wrong)
            .send()
            .await
            .expect("invalid callback response")
            .status(),
        400
    );
    assert_eq!(
        http.get(&url)
            .query(&params)
            .send()
            .await
            .expect("sign-in redirect")
            .status(),
        303
    );
    let consent = http
        .get(&url)
        .query(&params)
        .header("Cookie", &cookie)
        .send()
        .await
        .expect("consent");
    assert_eq!(consent.status(), 200);
    let allow = async |source: &str| {
        http.post(&url)
            .query(&params)
            .header("Cookie", &cookie)
            .header("Origin", source)
            .form(&[("decision", "allow")])
            .send()
            .await
            .expect("approve")
    };
    assert_eq!(allow("https://wrong.example").await.status(), 403);
    let code = async || {
        let response = allow(origin).await;
        assert_eq!(response.status(), 303);
        let target = reqwest::Url::parse(
            response.headers()["location"]
                .to_str()
                .expect("callback header"),
        )
        .expect("callback URL");
        target
            .query_pairs()
            .find(|(k, _)| k == "code")
            .expect("authorization code")
            .1
            .into_owned()
    };
    let redeem = async |value: &str, proof: &str| {
        http.post(format!("{}/-/oauth/token", forge.base))
            .form(&[
                ("client_id", client_id),
                ("redirect_uri", redirect),
                ("resource", &resource),
                ("grant_type", "authorization_code"),
                ("code", value),
                ("code_verifier", proof),
            ])
            .send()
            .await
            .expect("redeem")
    };
    assert_eq!(redeem(&code().await, &"b".repeat(43)).await.status(), 400);
    let valid = code().await;
    let response = redeem(&valid, &verifier).await;
    assert_eq!(response.status(), 200);
    assert_eq!(response.headers()["cache-control"], "no-store");
    assert_eq!(redeem(&valid, &verifier).await.status(), 400);
    response
        .json::<serde_json::Value>()
        .await
        .expect("OAuth response")["access_token"]
        .as_str()
        .expect("MCP access")
        .to_owned()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires node, npm ci in mcp, git http-backend and Rivet"]
async fn clone_push_and_draft() {
    let mut node = Command::new("node")
        .arg("../../mcp/e2e.js")
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("node");
    let mut lines = BufReader::new(node.stdout.take().expect("stdout")).lines();
    let port: u16 = lines
        .next_line()
        .await
        .expect("port")
        .expect("fixture ready")
        .parse()
        .expect("port number");
    let origin = lines
        .next_line()
        .await
        .expect("read fixture origin")
        .expect("fixture origin");
    let host = WalgitClient::new(
        &format!("http://127.0.0.1:{port}"),
        Some("fixture-host".into()),
    );
    let forge = Forge::start_with_host(
        "pulls",
        Default::default(),
        Default::default(),
        Some(Arc::new(host)),
        Some(&origin),
    )
    .await;
    forge
        .ok("/-/api/tree", json!({"kind":"group","slug":"acme"}))
        .await;
    forge
        .ok("/-/api/tree/acme", json!({"kind":"repo","slug":"api"}))
        .await;
    forge
        .ok("/-/api/tree/acme", json!({"kind":"repo","slug":"other"}))
        .await;
    let base = forge.gateway(Default::default(), vec![]).await;
    let session = common::sign_in_oidc(&base, "alice", "/", None)
        .await
        .session();
    let writer = login(&forge, &origin, &session, "repo:read repo:write").await;
    let reader = login(&forge, &origin, &session, "repo:read").await;
    let config = json!({"upstream":forge.base,"writer":writer,"reader":reader});
    node.stdin
        .take()
        .expect("stdin")
        .write_all(config.to_string().as_bytes())
        .await
        .expect("configure fixture");
    let status = tokio::time::timeout(std::time::Duration::from_secs(60), node.wait())
        .await
        .expect("fixture timeout")
        .expect("node status");
    assert!(status.success());
    let (status, draft) = forge.get("/-/api/tree/acme/api/-/pulls/1").await;
    assert_eq!(status, 200);
    assert_eq!(draft["draft"], true);
    assert_eq!(draft["head"], "feature/test");
    assert_eq!(forge.get("/-/api/tree/acme/api/-/pulls/2").await.0, 404);
    let events = forge.get("/-/api/tree/acme/api/-/activity").await.1;
    assert_eq!(
        events["events"]
            .as_array()
            .expect("events")
            .iter()
            .filter(|e| e["type"] == "pull.drafted")
            .count(),
        1
    );
    let author = lines
        .next_line()
        .await
        .expect("read Git principal")
        .expect("Git principal");
    assert_eq!(draft["author"], author);
    eprintln!("Verified persisted draft, event count and account.");

    check_grants(&forge, &origin, &reader).await;
    eprintln!("Verified audience, scope, pairing replay and expiry.");
    let writing = exchange(&forge, &origin, &writer)
        .await
        .json::<serde_json::Value>()
        .await
        .expect("writer exchange");
    let minted = forge
        .http
        .post(format!("{}/-/oauth/api/git-credentials", forge.base))
        .header("X-Tartan-Repository", "acme/api")
        .bearer_auth(writing["access_token"].as_str().expect("writer API"))
        .json(&json!({"push":true}))
        .send()
        .await
        .expect("mint push credentials")
        .json::<serde_json::Value>()
        .await
        .expect("push mint");
    assert_eq!(minted["expires_in"], 120);
    let key = minted["access_token"].as_str().expect("push token");
    let receive = |secret: String| {
        let (http, base) = (forge.http.clone(), forge.base.clone());
        async move {
            http.get(format!(
                "{base}/acme/api.git/info/refs?service=git-receive-pack"
            ))
            .bearer_auth(secret)
            .send()
            .await
            .expect("receive-pack")
            .status()
        }
    };
    assert_ne!(receive(key.to_owned()).await, 403);
    forge.clock.advance(std::time::Duration::from_secs(121));
    assert_eq!(receive(key.to_owned()).await, 401);
    forge.clock.advance(std::time::Duration::from_secs(1801));
    assert_eq!(exchange(&forge, &origin, &writer).await.status(), 400);
    let fresh = login(&forge, &origin, &session, "repo:read").await;
    let out = common::browser()
        .post(format!("{base}/-/auth/logout"))
        .header("origin", &base)
        .header("cookie", format!("tartan_session={session}"))
        .send()
        .await
        .expect("logout");
    assert_eq!(out.status(), 204);
    assert_eq!(exchange(&forge, &origin, &fresh).await.status(), 400);
    eprintln!("Verified logout and MCP expiry. Stopping fixture.");
    forge.stop().await;
}

async fn exchange(forge: &Forge, origin: &str, writer: &str) -> reqwest::Response {
    forge
        .http
        .post(format!("{}/-/oauth/token", forge.base))
        .form(&[
            (
                "grant_type",
                "urn:ietf:params:oauth:grant-type:token-exchange",
            ),
            (
                "subject_token_type",
                "urn:ietf:params:oauth:token-type:access_token",
            ),
            ("subject_token", writer),
            ("resource", &format!("{origin}/-/oauth/api")),
        ])
        .send()
        .await
        .expect("token exchange")
}

async fn check_grants(forge: &Forge, origin: &str, reader: &str) {
    let api = exchange(forge, origin, reader)
        .await
        .json::<serde_json::Value>()
        .await
        .expect("exchange response");
    let url = format!("{}/-/oauth", forge.base);
    let api = api["access_token"].as_str().expect("API access");
    let mint = async |push: bool, path: &str| {
        forge
            .http
            .post(format!("{url}/api/git-credentials"))
            .header("X-Tartan-Repository", path)
            .bearer_auth(api)
            .json(&json!({"push":push}))
            .send()
            .await
            .expect("mint Git credentials")
    };
    let access = mint(false, "acme/api")
        .await
        .json::<serde_json::Value>()
        .await
        .expect("Git grant response");
    assert_eq!(access["expires_in"], 300);
    let key = access["access_token"].as_str().expect("Git access");
    let status = async |secret: &str, repo: &str| {
        forge
            .http
            .get(format!(
                "{}/acme/{repo}.git/info/refs?service=git-receive-pack",
                forge.base
            ))
            .bearer_auth(secret)
            .send()
            .await
            .expect("Git receive-pack status")
            .status()
    };
    assert_eq!(status(reader, "api").await, 401);
    assert_eq!(status(api, "api").await, 401);
    assert_eq!(status(key, "api").await, 403);
    let other = forge
        .http
        .get(format!(
            "{}/acme/other.git/info/refs?service=git-upload-pack",
            forge.base
        ))
        .bearer_auth(key)
        .send()
        .await
        .expect("cross-repository check");
    assert_eq!(other.status(), 403);
    let repo = async |secret: &str| {
        forge
            .http
            .get(format!("{url}/api/repo"))
            .header("X-Tartan-Repository", "acme/api")
            .bearer_auth(secret)
            .send()
            .await
            .expect("repository status")
            .status()
    };
    assert_eq!(repo(key).await, 401);
    assert_eq!(repo(api).await, 200);
    // The API grant reads the tree and calls extension tools, and nothing else.
    let tree = async |method: reqwest::Method, path: &str, secret: &str| {
        forge
            .http
            .request(method, format!("{}/-/api{path}", forge.base))
            .bearer_auth(secret)
            .json(&json!({}))
            .send()
            .await
            .expect("tree request")
            .status()
    };
    use reqwest::Method;
    for path in [
        "/tree/acme/api/-/events?latest=true&n=1",
        "/tree/acme/api/-/config/status",
        "/tree/acme/api/-/tools",
    ] {
        assert_eq!(tree(Method::GET, path, api).await, 200, "{path}");
        assert_eq!(tree(Method::GET, path, key).await, 401, "{path}");
    }
    for (method, path) in [
        (Method::POST, "/tree/acme/api/-/extensions/x.y/actions/run"),
        (Method::POST, "/tree/acme"),
        (Method::GET, "/me"),
        (Method::GET, "/tokens"),
        (Method::PUT, "/subscribers/agent"),
    ] {
        assert_eq!(tree(method, path, api).await, 403, "{path}");
    }
    // A token minted for another repository is bound to it and refused here.
    let elsewhere = mint(false, "acme/other").await;
    assert_eq!(elsewhere.status(), 200);
    let elsewhere = elsewhere.json::<serde_json::Value>().await.expect("other");
    let elsewhere = elsewhere["access_token"].as_str().expect("other token");
    assert_eq!(status(elsewhere, "api").await, 403);
    let minted = mint(false, "acme/api").await;
    assert_eq!(minted.status(), 200);
    let minted = minted.json::<serde_json::Value>().await.expect("minted");
    assert_eq!(minted["expires_in"], 300);
    let minted = minted["access_token"].as_str().expect("minted token");
    assert_eq!(status(minted, "other").await, 403);
    assert_eq!(repo(minted).await, 401);
    // A read-only account cannot mint a push token.
    assert_eq!(mint(true, "acme/api").await.status(), 403);
    forge.clock.advance(std::time::Duration::from_secs(61));
    assert_eq!(repo(api).await, 401);
    forge.clock.advance(std::time::Duration::from_secs(240));
    assert_eq!(status(key, "api").await, 401);
}
