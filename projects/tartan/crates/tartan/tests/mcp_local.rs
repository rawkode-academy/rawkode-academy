//! MCP OAuth for a program on the person's computer, such as Codex or Claude Code: it listens on
//! whichever port is free, so a listed local callback admits any port.
//!
//! Needs a Rivet engine binary: set `RIVET_ENGINE_BINARY_PATH` (see `scripts/e2e.sh`).

mod common;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tartan_config::deployment::Readers;
use tartan_forge::identity_handle;
use tartan_identity_api::SignInOidc;

use common::{Forge, PROVIDER, browser};

const ORIGIN: &str = "https://forge.example";
const CALLBACK: &str = "https://client.example/callback";
const COOKIE: &str = "__Host-tartan_session";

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

async fn register(base: &str, redirects: &[&str]) -> (u16, Value) {
    let response = browser()
        .post(format!("{base}/-/oauth/register"))
        .json(&serde_json::json!({
            "client_name": "Codex",
            "redirect_uris": redirects,
            "grant_types": ["authorization_code", "refresh_token"],
            "response_types": ["code"],
            "token_endpoint_auth_method": "none",
            "application_type": "native",
        }))
        .send()
        .await
        .expect("the registration endpoint answers");
    let status = response.status().as_u16();
    (status, response.json().await.expect("JSON"))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_program_on_the_persons_computer_signs_in_on_any_port() {
    const LOCAL: &str = "http://127.0.0.1:40575/callback";
    let forge = Forge::start_with_host(
        "mcp-local",
        Readers::SignedIn,
        tartan_forge::IdentityLimits::default(),
        None,
        Some(ORIGIN),
    )
    .await;
    let base = forge.base.clone();
    let signed_in = identity_handle(&forge.client)
        .expect("identity")
        .send(SignInOidc {
            provider: PROVIDER.to_owned(),
            subject: "bob".to_owned(),
            name: None,
            email: None,
            username: None,
            device: Some("Firefox".to_owned()),
        })
        .await
        .expect("signed in");
    let cookie = format!("{COOKIE}={}", signed_in.session.secret);

    // A client that also registers addresses Tartan refuses is told which it may use.
    let (status, registered) = register(&base, &[LOCAL]).await;
    assert_eq!(status, 201, "{registered}");
    assert_eq!(registered["redirect_uris"], serde_json::json!([LOCAL]));
    let (status, registered) = register(
        &base,
        &[
            "cursor://anysphere.cursor-mcp/oauth/callback",
            "https://www.cursor.com/agents/mcp/oauth/callback",
            "http://localhost:8787/callback",
        ],
    )
    .await;
    assert_eq!(status, 201, "{registered}");
    assert_eq!(
        registered["redirect_uris"],
        serde_json::json!(["http://localhost:8787/callback"])
    );
    for refused in [
        "http://127.0.0.1:40575/other",
        "http://192.168.1.2:40575/callback",
        "https://evil.example/callback",
    ] {
        let (status, answer) = register(&base, &[refused]).await;
        assert_eq!(status, 400, "{refused}");
        assert_eq!(answer["error"], "invalid_redirect_uri", "{refused}");
    }

    let verifier = URL_SAFE_NO_PAD.encode([9_u8; 32]);
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let resource = format!("{ORIGIN}/mcp");
    let query = |redirect: &str, method: &str| {
        [
            ("client_id", "tartan-mcp".to_owned()),
            ("redirect_uri", redirect.to_owned()),
            ("resource", resource.clone()),
            ("response_type", "code".to_owned()),
            ("code_challenge", challenge.clone()),
            ("code_challenge_method", method.to_owned()),
            ("state", "xyz".to_owned()),
            ("scope", "repo:read".to_owned()),
        ]
    };
    let consent = async |redirect: &str, method: &str| {
        let page = browser()
            .get(format!("{base}/-/oauth/authorize"))
            .query(&query(redirect, method))
            .header("cookie", &cookie)
            .send()
            .await
            .expect("consent");
        (page.status().as_u16(), page.text().await.expect("a page"))
    };

    // The page says where access goes, and an address or a method Tartan refuses has no page.
    let (status, page) = consent(LOCAL, "S256").await;
    assert_eq!(status, 200, "{page}");
    assert!(page.contains("A program on your computer"), "{page}");
    assert!(page.contains("127.0.0.1, port 40575"), "{page}");
    let (_, page) = consent(CALLBACK, "S256").await;
    assert!(page.contains("client.example wants access"), "{page}");
    assert_eq!(consent("http://10.0.0.1:1/callback", "S256").await.0, 400);
    assert_eq!(consent(LOCAL, "plain").await.0, 400);

    let allow = async || {
        let allowed = browser()
            .post(format!("{base}/-/oauth/authorize"))
            .query(&query(LOCAL, "S256"))
            .header("cookie", &cookie)
            .header("origin", ORIGIN)
            .form(&[("decision", "allow")])
            .send()
            .await
            .expect("approve");
        let location = allowed.headers()["location"].to_str().expect("a location");
        assert!(location.starts_with(LOCAL), "{location}");
        reqwest::Url::parse(location)
            .expect("a URL")
            .query_pairs()
            .find(|(name, _)| name == "code")
            .expect("a code")
            .1
            .into_owned()
    };
    let redeem = async |code: &str, redirect: &str, verifier: &str| {
        token(
            &base,
            &[
                ("grant_type", "authorization_code"),
                ("client_id", "tartan-mcp"),
                ("code", code),
                ("code_verifier", verifier),
                ("redirect_uri", redirect),
                ("resource", &resource),
            ],
        )
        .await
    };

    // The code is bound to the approved port and to the program that asked, and a wrong attempt
    // spends it.
    let code = allow().await;
    let other = "http://127.0.0.1:40576/callback";
    assert_eq!(
        redeem(&code, other, &verifier).await.1["error"],
        "invalid_grant"
    );
    assert_eq!(
        redeem(&code, LOCAL, &verifier).await.1["error"],
        "invalid_grant"
    );
    let guess = URL_SAFE_NO_PAD.encode([8_u8; 32]);
    let code = allow().await;
    assert_eq!(
        redeem(&code, LOCAL, &guess).await.1["error"],
        "invalid_grant"
    );

    let code = allow().await;
    let (status, issued) = redeem(&code, LOCAL, &verifier).await;
    assert_eq!(status, 200, "{issued}");
    assert!(issued["refresh_token"].is_string());
    let sessions: Value = browser()
        .get(format!("{base}/-/api/sessions"))
        .header("cookie", &cookie)
        .send()
        .await
        .expect("sessions")
        .json()
        .await
        .expect("JSON");
    assert!(
        sessions
            .as_array()
            .expect("a list")
            .iter()
            .any(|session| session["kind"] == "mcp"
                && session["device"] == "Program on your computer"),
        "{sessions}"
    );

    // A fresh client with just the read scope can use the advertised
    // catalogue to find a stable name inside a nested repository.
    forge
        .ok("/-/api/tree", json!({"kind":"group","slug":"acme"}))
        .await;
    forge
        .ok("/-/api/tree/acme", json!({"kind":"group","slug":"tools"}))
        .await;
    forge
        .ok(
            "/-/api/tree/acme/tools",
            json!({"kind":"repo","slug":"mono"}),
        )
        .await;
    let map = forge
        .push_files(
            "acme/tools/mono",
            &[
                ("cue.mod/module.cue", common::PLAIN_MODULE),
                (
                    "projects/tartan/env.cue",
                    "package cuenv\nname: \"tartan\"\ndisplayName: \"Tartan\"\n",
                ),
                (
                    "infra/env.cue",
                    "package cuenv\nname: \"infrastructure-tartan\"\ndisplayName: \"Tartan\"\n",
                ),
            ],
        )
        .await;
    forge
        .until(
            "projects discovered",
            async || forge.get("/-/api/tree/acme/tools/mono/-/projects").await.1,
            |list| list.as_array().is_some_and(|a| a.len() == 2),
        )
        .await;

    // The grant belongs to Bob. Alice, the forge owner, can see a
    // second repository and the group containing only that repository.
    forge
        .ok("/-/api/tree", json!({"kind":"group","slug":"secret"}))
        .await;
    forge
        .ok("/-/api/tree/secret", json!({"kind":"repo","slug":"vault"}))
        .await;
    forge
        .ok("/-/api/tree/secret", json!({"kind":"group","slug":"empty"}))
        .await;
    let private = forge
        .push_config("secret/vault", Some("package tartan\nprivate: true\n"))
        .await;
    forge
        .until(
            "private repository configured",
            async || {
                forge
                    .get("/-/api/tree/secret/vault/-/config/status")
                    .await
                    .1
            },
            |status| status["applied"]["commit"] == private,
        )
        .await;

    let rpc = async |method: &str, params: Value| {
        let answer = browser()
            .post(format!("{base}/mcp"))
            .bearer_auth(issued["access_token"].as_str().expect("access token"))
            .json(&json!({"jsonrpc":"2.0","id":1,"method":method,"params":params}))
            .send()
            .await
            .expect("MCP");
        assert!(answer.status().is_success(), "{}", answer.status());
        answer.json::<Value>().await.expect("JSON")["result"].clone()
    };
    forge
        .git
        .mains
        .lock()
        .expect("refs")
        .insert("acme/tools/mono".into(), map.clone());
    let handshake = rpc("initialize", json!({})).await;
    let workflow = handshake["instructions"].as_str().expect("guidance");
    assert!(workflow.contains("get_repository_context"));
    assert!(!workflow.contains("Test forge guidance"));
    assert!(!workflow.contains("acme/tools/mono"));

    let context = rpc(
        "tools/call",
        json!({"name":"get_repository_context","arguments":{"repository":"acme/tools/mono", "project":"tartan"}}),
    )
    .await;
    let guide = &context["structuredContent"]["agentGuidance"];
    assert_eq!(guide["workflow"], workflow, "{context}");
    assert_eq!(guide["forge"], "Test forge guidance");
    assert_eq!(guide["project"]["root"], "projects/tartan");
    assert_eq!(guide["project"]["sha"], map);
    assert_eq!(guide["project"]["ciPipelines"], json!([]));

    // A push is visible to Git before discovery catches up.
    forge
        .git
        .mains
        .lock()
        .expect("refs")
        .insert("acme/tools/mono".into(), "a".repeat(40));
    let changed = rpc(
        "tools/call",
        json!({"name":"get_repository_context","arguments":{"repository":"acme/tools/mono", "project":"tartan"}}),
    )
    .await;
    assert_eq!(changed["structuredContent"]["projectsAtHead"], false);
    assert!(changed["structuredContent"]["agentGuidance"]["project"].is_null());
    assert_eq!(
        changed["structuredContent"]["agentGuidance"]["workflow"],
        workflow
    );

    let hidden = rpc(
        "tools/call",
        json!({"name":"get_repository_context","arguments":{"repository":"secret/vault"}}),
    )
    .await;
    assert_eq!(hidden["isError"], true);
    assert!(!hidden.to_string().contains("Test forge guidance"));
    assert!(!hidden.to_string().contains(&private));

    let catalogue = rpc("tools/list", json!({})).await;
    let tools = catalogue["tools"].as_array().expect("tools");
    for name in ["find_projects", "find_repositories"] {
        let tool = tools
            .iter()
            .find(|tool| tool["name"] == name)
            .expect("discovery tool");
        assert_eq!(tool["annotations"]["readOnlyHint"], true);
        assert!(tool["inputSchema"].get("required").is_none());
    }
    let listing = rpc(
        "tools/call",
        json!({"name":"find_repositories","arguments":{}}),
    )
    .await;
    let nodes = listing["structuredContent"]["nodes"]
        .as_array()
        .expect("nodes");
    assert_eq!(nodes.len(), 3, "{listing}");
    assert_eq!(nodes[2]["repository"], "acme/tools/mono");
    assert!(!listing.to_string().contains("secret"));
    assert!(!listing.to_string().contains("vault"));
    let found = rpc(
        "tools/call",
        json!({"name":"find_projects","arguments":{"query":"Tartan"}}),
    )
    .await;
    let rows = &found["structuredContent"]["projects"];
    assert_eq!(rows[0]["name"], "tartan", "{found}");
    assert_eq!(
        rows[0]["url"],
        "https://forge.example/acme/tools/mono/-/p/tartan"
    );
    assert_eq!(rows[1]["name"], "infrastructure-tartan");
    forge.stop().await;
}
