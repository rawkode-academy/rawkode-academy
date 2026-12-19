//! Who may do what (design D4, spec forge-access): the rights table under each `readers` mode,
//! sessions of both kinds, access tokens and their limits, the `Origin` check, and the routes
//! that stay outside `authenticate`.
//!
//! One engine and one set of actors serve three gateways, one per read mode: rights are computed
//! in the gateway from `owners` and `readers`, so each gateway shows the forge as that mode would.
//!
//! Needs a Rivet engine binary: set `RIVET_ENGINE_BINARY_PATH` (see `scripts/e2e.sh`).

mod common;

use serde_json::{Value, json};
use tartan_config::deployment::Readers;

use common::{Forge, browser, sign_in};

/// How a test request authenticates.
#[derive(Clone, Copy)]
enum As<'a> {
    Nobody,
    /// A session cookie, sent with the forge's own `Origin`.
    Cookie(&'a str),
    /// A session cookie sent with no `Origin`, as a cross-site form would arrive.
    CookieNoOrigin(&'a str),
    Bearer(&'a str),
    /// A bearer credential and a cookie at once.
    Both(&'a str, &'a str),
}

async fn call(
    base: &str,
    who: As<'_>,
    method: reqwest::Method,
    path: &str,
    body: Option<Value>,
) -> (u16, Value, reqwest::header::HeaderMap) {
    let mut request = browser().request(method, format!("{base}{path}"));
    match who {
        As::Nobody => {}
        As::Cookie(session) => {
            request = request
                .header("cookie", format!("tartan_session={session}"))
                .header("origin", base);
        }
        As::CookieNoOrigin(session) => {
            request = request.header("cookie", format!("tartan_session={session}"));
        }
        As::Bearer(secret) => request = request.bearer_auth(secret),
        As::Both(secret, session) => {
            request = request
                .bearer_auth(secret)
                .header("cookie", format!("tartan_session={session}"));
        }
    }
    if let Some(body) = body {
        request = request.json(&body);
    }
    let response = request.send().await.expect("the gateway answers");
    let status = response.status().as_u16();
    let headers = response.headers().clone();
    let text = response.text().await.unwrap_or_default();
    (
        status,
        serde_json::from_str(&text).unwrap_or(Value::String(text)),
        headers,
    )
}

async fn get(base: &str, who: As<'_>, path: &str) -> u16 {
    call(base, who, reqwest::Method::GET, path, None).await.0
}

async fn post(base: &str, who: As<'_>, path: &str, body: Value) -> u16 {
    call(base, who, reqwest::Method::POST, path, Some(body))
        .await
        .0
}

async fn cli_session(forge: &Forge, who: &str) -> String {
    common::cli_session(forge, who).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn rights_by_read_mode() {
    let forge = Forge::start("access").await;
    let private = forge.base.clone();
    let devnet = forge.identity.devnet.clone();
    let bob_did = devnet.did("bob.test").await.expect("bob");
    let open = forge.gateway(Readers::SignedIn, Vec::new()).await;
    let listed = forge
        .gateway(
            Readers::Listed(vec![bob_did.parse().expect("a DID")]),
            Vec::new(),
        )
        .await;

    // The owner sets up a group and repositories with their token.
    assert_eq!(
        forge
            .post("/-/api/tree", json!({"kind": "group", "slug": "acme"}))
            .await
            .0,
        201
    );
    assert_eq!(
        forge
            .post("/-/api/tree/acme", json!({"kind": "repo", "slug": "api"}))
            .await
            .0,
        201
    );
    assert_eq!(
        forge
            .post("/-/api/tree/acme", json!({"kind": "repo", "slug": "web"}))
            .await
            .0,
        201
    );

    let alice = sign_in(&private, "alice.test", "/", None).await.session();
    let bob = sign_in(&private, "bob.test", "/", None).await.session();
    let carol = sign_in(&private, "carol.test", "/", None).await.session();

    // Public reads do not grant account or write privileges, and strip internal metadata.
    for path in [
        "/-/api/tree",
        "/-/api/tree?flat=1",
        "/-/api/tree/acme",
        "/-/api/tree/acme/api",
        "/-/api/tree/acme/api/-/contributions",
    ] {
        assert_eq!(get(&private, As::Nobody, path).await, 200, "{path}");
        assert_eq!(get(&private, As::Cookie(&bob), path).await, 200, "{path}");
    }
    let (status, guest_repo, _) = call(
        &private,
        As::Nobody,
        reqwest::Method::GET,
        "/-/api/tree/acme/api",
        None,
    )
    .await;
    assert_eq!(status, 200);
    for stripped in ["id", "parent_id", "pool", "hosted_in", "git_location"] {
        assert!(
            guest_repo.get(stripped).is_none(),
            "guest repo response must strip {stripped}: {guest_repo}"
        );
    }
    let (status, guest_group, _) = call(
        &private,
        As::Nobody,
        reqwest::Method::GET,
        "/-/api/tree/acme",
        None,
    )
    .await;
    assert_eq!(status, 200);
    for stripped in ["id", "parent_id", "pool", "hosted_in"] {
        assert!(
            guest_group.get(stripped).is_none(),
            "guest group response must strip {stripped}: {guest_group}"
        );
    }
    // GET requests with a non-empty body are rejected before buffering 16 MiB.
    let bad_get_body = browser()
        .get(format!("{private}/-/api/tree/acme/api"))
        .body("unexpected")
        .send()
        .await
        .expect("gateway answers");
    assert_eq!(bad_get_body.status().as_u16(), 413);
    // Placements and mirrors require admin rights, never readable by guests or readers.
    assert_eq!(
        get(&private, As::Nobody, "/-/api/placements/group/acme").await,
        401
    );
    assert_eq!(
        get(&open, As::Cookie(&bob), "/-/api/placements/group/acme").await,
        403
    );
    assert_eq!(
        get(&private, As::Cookie(&alice), "/-/api/placements/group/acme").await,
        200
    );
    assert_eq!(
        get(&private, As::Nobody, "/-/api/tree/acme/api/-/mirrors").await,
        401
    );
    assert_eq!(
        get(&open, As::Cookie(&bob), "/-/api/tree/acme/api/-/mirrors").await,
        403
    );
    assert_eq!(
        get(
            &private,
            As::Cookie(&alice),
            "/-/api/tree/acme/api/-/mirrors"
        )
        .await,
        200
    );
    assert_eq!(get(&private, As::Nobody, "/-/api/notifications").await, 401);
    assert_eq!(
        post(
            &private,
            As::Nobody,
            "/-/api/tree",
            json!({"kind":"group","slug":"new"})
        )
        .await,
        401
    );
    let (status, me, _) = call(
        &private,
        As::Nobody,
        reqwest::Method::GET,
        "/-/api/me",
        None,
    )
    .await;
    assert_eq!((status, me["anonymous"].clone()), (200, json!(true)));

    // Owners read, write and administer.
    assert_eq!(get(&private, As::Cookie(&alice), "/-/api/tree").await, 200);
    assert_eq!(
        post(
            &private,
            As::Cookie(&alice),
            "/-/api/tree",
            json!({"kind": "group", "slug": "beta"})
        )
        .await,
        201
    );

    // Public browsing does not grant forge-wide rights.
    for path in ["/-/api/packages", "/-/api/tokens"] {
        assert_eq!(get(&private, As::Cookie(&bob), path).await, 403, "{path}");
    }
    assert_eq!(
        post(
            &private,
            As::Cookie(&bob),
            "/-/api/tree",
            json!({"kind": "group", "slug": "x"})
        )
        .await,
        403
    );
    let (_, me, _) = call(
        &private,
        As::Cookie(&bob),
        reqwest::Method::GET,
        "/-/api/me",
        None,
    )
    .await;
    assert_eq!(me["rights"], json!([]));
    assert_eq!(me["did"], json!(bob_did));
    // Their own sessions stay theirs to see and end.
    assert_eq!(
        get(&private, As::Cookie(&bob), "/-/api/sessions").await,
        200
    );

    // readers "signed_in": every signed-in person reads, and only reads.
    assert_eq!(get(&open, As::Cookie(&bob), "/-/api/tree/acme").await, 200);
    assert_eq!(get(&open, As::Cookie(&carol), "/-/api/tree").await, 200);
    assert_eq!(
        post(
            &open,
            As::Cookie(&bob),
            "/-/api/tree",
            json!({"kind": "group", "slug": "x"})
        )
        .await,
        403
    );
    // An extension action always writes, so a reader's is refused at the gateway. A reader's
    // tool call reaches the installation, which runs only tools declared `access: "read"`
    // (tested with Issues and Kanban installed in tests/kanban.rs); here none is installed.
    let act = "/-/api/tree/acme/api/-/extensions/issues.tartan.rawkode.academy/actions/close";
    let (status, refusal, _) = call(
        &open,
        As::Cookie(&bob),
        reqwest::Method::POST,
        act,
        Some(json!({})),
    )
    .await;
    assert_eq!(status, 403);
    assert!(refusal.to_string().contains("read-only"), "{refusal}");
    let tool = "/-/api/tree/acme/api/-/extensions/issues.tartan.rawkode.academy/tools/create";
    let (status, refusal, _) = call(
        &open,
        As::Cookie(&bob),
        reqwest::Method::POST,
        tool,
        Some(json!({})),
    )
    .await;
    assert_eq!(status, 404, "{refusal}");
    let (_, me, _) = call(
        &open,
        As::Cookie(&bob),
        reqwest::Method::GET,
        "/-/api/me",
        None,
    )
    .await;
    assert_eq!(me["rights"], json!(["read"]));

    // A cached path must never confer access. Visibility follows accepted
    // CUE changes, including a return to public when the configuration is removed.
    let web = "/-/api/tree/acme/web";
    assert_eq!(get(&private, As::Nobody, web).await, 200);
    let apply = async |config: Option<&str>| {
        let commit = forge.push_config("acme/web", config).await;
        tokio::time::timeout(std::time::Duration::from_secs(20), async {
            loop {
                let (_, status) = forge.get("/-/api/tree/acme/web/-/config/status").await;
                if status["applied"]["commit"] == commit {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            }
        })
        .await
        .expect("configuration applied");
    };
    apply(Some("package tartan\nprivate: true\n")).await;
    for suffix in ["", "/-/code/refs", "/-/contributions", "/-/config/status"] {
        let (status, _, headers) = call(
            &private,
            As::Nobody,
            reqwest::Method::GET,
            &format!("{web}{suffix}"),
            None,
        )
        .await;
        assert_eq!(status, 404);
        assert!(!headers.contains_key("server-timing"));
    }
    assert_eq!(
        get(
            &private,
            As::Nobody,
            "/acme/web.git/info/refs?service=git-upload-pack"
        )
        .await,
        401
    );
    for path in ["/-/api/tree/acme", "/-/api/tree?flat=1"] {
        let (code, listing, _) = call(&private, As::Nobody, reqwest::Method::GET, path, None).await;
        assert_eq!(code, 200);
        assert!(listing.to_string().contains("acme/api"));
        assert!(!listing.to_string().contains("acme/web"));
    }
    assert_eq!(get(&listed, As::Cookie(&bob), web).await, 200);
    assert_eq!(get(&listed, As::Cookie(&carol), web).await, 404);
    assert_eq!(get(&private, As::Cookie(&alice), web).await, 200);
    apply(None).await;
    assert_eq!(get(&private, As::Nobody, web).await, 200);

    // Mirror deploy keys stay unprovisioned on GET and require admin + CSRF-checked POST to create.
    // Query `open` (a second gateway with its own fresh SecretStore that did not receive the push
    // webhook) so no background mirror sync races with the read-only GET check.
    apply(Some(
        "package tartan\nmirrors: github: url: \"git@github.com:acme/web.git\"\n",
    ))
    .await;
    let (code, listed_mirrors, _) = call(
        &open,
        As::Cookie(&alice),
        reqwest::Method::GET,
        "/-/api/tree/acme/web/-/mirrors",
        None,
    )
    .await;
    assert_eq!(code, 200, "{listed_mirrors}");
    assert_eq!(listed_mirrors[0]["name"], json!("github"));
    assert_eq!(
        listed_mirrors[0]["public_key"],
        json!(""),
        "GET /-/mirrors must remain read-only and not auto-provision deploy keys"
    );
    assert_eq!(
        call(
            &open,
            As::Nobody,
            reqwest::Method::POST,
            "/-/api/tree/acme/web/-/mirrors/github/key",
            None,
        )
        .await
        .0,
        401
    );
    assert_eq!(
        call(
            &open,
            As::Cookie(&bob),
            reqwest::Method::POST,
            "/-/api/tree/acme/web/-/mirrors/github/key",
            None,
        )
        .await
        .0,
        403
    );
    assert_eq!(
        call(
            &open,
            As::CookieNoOrigin(&alice),
            reqwest::Method::POST,
            "/-/api/tree/acme/web/-/mirrors/github/key",
            None,
        )
        .await
        .0,
        403
    );
    assert_eq!(
        call(
            &open,
            As::Cookie(&alice),
            reqwest::Method::GET,
            "/-/api/tree/acme/web/-/mirrors/github/key",
            None,
        )
        .await
        .0,
        405
    );
    assert_eq!(
        call(
            &open,
            As::Cookie(&alice),
            reqwest::Method::POST,
            "/-/api/tree/acme/web/-/mirrors/missing/key",
            None,
        )
        .await
        .0,
        404
    );
    let (code, provisioned, _) = call(
        &open,
        As::Cookie(&alice),
        reqwest::Method::POST,
        "/-/api/tree/acme/web/-/mirrors/github/key",
        None,
    )
    .await;
    assert_eq!(code, 200, "{provisioned}");
    let public_key = provisioned["public_key"]
        .as_str()
        .expect("provisioned public_key");
    assert!(public_key.starts_with("ssh-ed25519 "), "{provisioned}");
    let (code, again, _) = call(
        &open,
        As::Cookie(&alice),
        reqwest::Method::POST,
        "/-/api/tree/acme/web/-/mirrors/github/key",
        None,
    )
    .await;
    assert_eq!(code, 200, "{again}");
    assert_eq!(again["public_key"], json!(public_key));
    let (code, after_get, _) = call(
        &open,
        As::Cookie(&alice),
        reqwest::Method::GET,
        "/-/api/tree/acme/web/-/mirrors",
        None,
    )
    .await;
    assert_eq!(code, 200, "{after_get}");
    assert_eq!(after_get[0]["public_key"], json!(public_key));
    apply(None).await;

    // Private-only groups are hidden from guests (both in listings and direct reads).
    assert_eq!(
        forge
            .post("/-/api/tree", json!({"kind": "group", "slug": "secret"}))
            .await
            .0,
        201
    );
    assert_eq!(
        forge
            .post(
                "/-/api/tree/secret",
                json!({"kind": "repo", "slug": "vault"})
            )
            .await
            .0,
        201
    );
    let vault_commit = forge
        .push_config("secret/vault", Some("package tartan\nprivate: true\n"))
        .await;
    tokio::time::timeout(std::time::Duration::from_secs(20), async {
        loop {
            let (_, status) = forge.get("/-/api/tree/secret/vault/-/config/status").await;
            if status["applied"]["commit"] == vault_commit {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("vault config applied");
    assert_eq!(get(&private, As::Nobody, "/-/api/tree/secret").await, 404);
    for path in ["/-/api/tree", "/-/api/tree?flat=1"] {
        let (code, listing, _) = call(&private, As::Nobody, reqwest::Method::GET, path, None).await;
        assert_eq!(code, 200);
        assert!(
            !listing.to_string().contains("secret"),
            "private-only group leaked in {path}: {listing}"
        );
    }
    assert_eq!(
        get(&private, As::Cookie(&alice), "/-/api/tree/secret").await,
        200
    );

    assert_eq!(get(&listed, As::Cookie(&bob), "/-/api/tree").await, 200);
    assert_eq!(get(&listed, As::Cookie(&carol), "/-/api/tree").await, 200);

    // A CLI session has its person's rights and needs no Origin.
    let cli = cli_session(&forge, &forge.identity.owner).await;
    assert_eq!(
        post(
            &private,
            As::Bearer(&cli),
            "/-/api/tree",
            json!({"kind": "group", "slug": "gamma"})
        )
        .await,
        201
    );
    let bob_cli = cli_session(&forge, &bob_did).await;
    assert_eq!(
        get(&private, As::Bearer(&bob_cli), "/-/api/tree").await,
        200
    );
    assert_eq!(get(&open, As::Bearer(&bob_cli), "/-/api/tree").await, 200);

    // Cookie writes need the forge's own Origin: a cross-site form is refused.
    let (status, text, _) = call(
        &private,
        As::CookieNoOrigin(&alice),
        reqwest::Method::POST,
        "/-/api/tree",
        Some(json!({"slug": "delta"})),
    )
    .await;
    assert_eq!(status, 403);
    assert!(text.to_string().contains(&private), "{text}");

    // Tokens: created from a session, scoped, intersected with the DID's rights.
    let (status, made, _) = call(
        &private,
        As::Cookie(&alice),
        reqwest::Method::POST,
        "/-/api/tokens",
        Some(json!({"name": "ci", "scopes": ["read", "write"], "expires_in_days": 7})),
    )
    .await;
    assert_eq!(status, 201, "{made}");
    let write_token = made["secret"].as_str().expect("secret").to_owned();
    let write_id = made["token"]["id"].as_str().expect("id").to_owned();
    assert_eq!(
        get(&private, As::Bearer(&write_token), "/-/api/tree").await,
        200
    );
    assert_eq!(
        post(
            &private,
            As::Bearer(&write_token),
            "/-/api/tree",
            json!({"kind": "group", "slug": "eps"})
        )
        .await,
        403
    );
    // A token cannot make tokens or list sessions.
    assert_eq!(
        post(
            &private,
            As::Bearer(&write_token),
            "/-/api/tokens",
            json!({"name": "x", "scopes": ["read"], "expires_in_days": 1})
        )
        .await,
        403
    );
    let (_, me, _) = call(
        &private,
        As::Bearer(&write_token),
        reqwest::Method::GET,
        "/-/api/me",
        None,
    )
    .await;
    assert_eq!(
        (me["kind"].clone(), me["rights"].clone()),
        (json!("token"), json!(["read", "participate", "write"]))
    );
    // Revoked: refused at once in this process, even with a good cookie alongside.
    let (status, _, _) = call(
        &private,
        As::Cookie(&alice),
        reqwest::Method::DELETE,
        &format!("/-/api/tokens/{write_id}"),
        None,
    )
    .await;
    assert_eq!(status, 204);
    assert_eq!(
        get(&private, As::Both(&write_token, &alice), "/-/api/tree").await,
        401
    );
    assert_eq!(
        get(&private, As::Bearer("tartan_pat_unknown"), "/-/api/me").await,
        401
    );

    // A reader's token with every scope only reads.
    let (status, made, _) = call(
        &open,
        As::Cookie(&bob),
        reqwest::Method::POST,
        "/-/api/tokens",
        Some(json!({"name": "all", "scopes": ["read", "write", "admin"], "expires_in_days": 7})),
    )
    .await;
    assert_eq!(status, 201, "{made}");
    let bob_token = made["secret"].as_str().expect("secret").to_owned();
    assert_eq!(get(&open, As::Bearer(&bob_token), "/-/api/tree").await, 200);
    assert_eq!(
        post(
            &open,
            As::Bearer(&bob_token),
            "/-/api/tree",
            json!({"kind": "group", "slug": "zeta"})
        )
        .await,
        403
    );

    // A repository-limited admin token.
    let (status, made, _) = call(
        &private,
        As::Cookie(&alice),
        reqwest::Method::POST,
        "/-/api/tokens",
        Some(json!({"name": "api", "scopes": ["read", "write", "admin"], "repos": ["acme/api"], "expires_in_days": 7})),
    )
    .await;
    assert_eq!(status, 201, "{made}");
    let limited = made["secret"].as_str().expect("secret").to_owned();
    assert_eq!(
        get(&private, As::Bearer(&limited), "/-/api/tree/acme/api").await,
        200
    );
    assert_eq!(
        get(&private, As::Bearer(&limited), "/-/api/tree/acme").await,
        200
    );
    assert_eq!(
        get(&private, As::Bearer(&limited), "/-/api/tree/acme/web").await,
        403
    );
    assert_eq!(
        post(
            &private,
            As::Bearer(&limited),
            "/-/api/tree",
            json!({"kind": "group", "slug": "eta"})
        )
        .await,
        403
    );
    let (status, _, _) = call(
        &private,
        As::Bearer(&limited),
        reqwest::Method::PUT,
        "/-/api/placements",
        Some(json!({"target": "group/acme"})),
    )
    .await;
    assert_eq!(status, 403);
    assert_eq!(
        get(
            &private,
            As::Bearer(&limited),
            "/-/api/subscribers/all/events"
        )
        .await,
        403
    );
    assert_eq!(get(&private, As::Bearer(&limited), "/-/api/me").await, 200);
    assert_eq!(
        get(&private, As::Bearer(&limited), "/-/api/tree").await,
        403,
        "the top level is not addressed to a listed repository"
    );
    assert_eq!(
        get(&private, As::Bearer(&limited), "/-/api/tree?flat=1").await,
        403
    );
    // An encoded separator does not reach the listed repository's resources.
    assert_eq!(
        get(
            &private,
            As::Bearer(&limited),
            "/-/api/tree/acme%2Fapi%2F-%2Fextensions"
        )
        .await,
        403
    );

    // A group-limited token reaches every repository at any depth below its group.
    for (parent, kind, slug) in [
        ("/-/api/tree/acme", "group", "platform"),
        ("/-/api/tree/acme/platform", "group", "tools"),
        ("/-/api/tree/acme/platform/tools", "repo", "lint"),
    ] {
        assert_eq!(
            forge
                .post(parent, json!({"kind": kind, "slug": slug}))
                .await
                .0,
            201,
            "{parent} {slug}"
        );
    }
    let (status, made, _) = call(
        &private,
        As::Cookie(&alice),
        reqwest::Method::POST,
        "/-/api/tokens",
        Some(json!({"name": "platform", "scopes": ["read"], "repos": ["acme/platform/*"], "expires_in_days": 7})),
    )
    .await;
    assert_eq!(status, 201, "{made}");
    let platform = made["secret"].as_str().expect("secret").to_owned();
    assert_eq!(
        get(
            &private,
            As::Bearer(&platform),
            "/-/api/tree/acme/platform/tools/lint/-/extensions"
        )
        .await,
        200
    );
    assert_eq!(
        get(
            &private,
            As::Bearer(&platform),
            "/-/api/tree/acme/api/-/extensions"
        )
        .await,
        403
    );
    // Malformed repository limits are refused.
    for repos in [
        json!(["acme/*/api"]),
        json!(["*"]),
        json!(["Acme/api"]),
        json!(["acme//api"]),
    ] {
        let (status, body, _) = call(
            &private,
            As::Cookie(&alice),
            reqwest::Method::POST,
            "/-/api/tokens",
            Some(json!({"name": "bad", "scopes": ["read"], "repos": repos, "expires_in_days": 7})),
        )
        .await;
        assert_eq!(status, 400, "{repos}: {body}");
    }

    // Sessions: list with the current one marked, end the current one.
    let (status, sessions, _) = call(
        &private,
        As::Bearer(&cli),
        reqwest::Method::GET,
        "/-/api/sessions",
        None,
    )
    .await;
    assert_eq!(status, 200);
    let current: Vec<&Value> = sessions
        .as_array()
        .expect("list")
        .iter()
        .filter(|s| s["current"] == json!(true))
        .collect();
    assert_eq!(current.len(), 1);
    assert_eq!(current[0]["kind"], json!("cli"));
    assert_eq!(current[0]["device"], json!("laptop"));
    let (status, _, _) = call(
        &private,
        As::Bearer(&cli),
        reqwest::Method::DELETE,
        "/-/api/sessions/current",
        None,
    )
    .await;
    assert_eq!(status, 204);
    assert_eq!(get(&private, As::Bearer(&cli), "/-/api/me").await, 401);

    // Response headers on the API, auth routes, and the registry; webhooks need no credential.
    for path in ["/-/api/me", "/-/auth/providers"] {
        let (_, _, headers) = call(&private, As::Nobody, reqwest::Method::GET, path, None).await;
        assert_eq!(headers["x-content-type-options"], "nosniff", "{path}");
        assert_eq!(headers["referrer-policy"], "no-referrer", "{path}");
        assert_eq!(headers["x-frame-options"], "DENY", "{path}");
        assert_eq!(
            headers["content-security-policy"],
            "sandbox; default-src 'none'; frame-ancestors 'none'",
            "{path}"
        );
    }
    for health in ["/healthz", "/readyz", "/-/health"] {
        assert_eq!(get(&private, As::Nobody, health).await, 200, "{health}");
    }
    // `/v2/` asks for a credential so registry clients log in; resources need none.
    let (status, _, headers) = call(&private, As::Nobody, reqwest::Method::GET, "/v2/", None).await;
    assert_eq!(status, 401);
    assert_eq!(headers["www-authenticate"], "Basic realm=\"Tartan\"");
    assert_eq!(headers["x-content-type-options"], "nosniff");
    assert_eq!(headers["referrer-policy"], "no-referrer");
    assert_eq!(headers["x-frame-options"], "DENY");
    assert_eq!(
        headers["content-security-policy"],
        "sandbox; default-src 'none'; frame-ancestors 'none'"
    );
    assert_eq!(forge.hook(&json!([])).await, 204);

    participants_on_a_private_forge(&forge).await;
    forge.stop().await;
}

/// Participants (spec forge-access): on a private forge (`readers` left at `"owners"`), carol,
/// listed in `participants`, reads and holds `participate`, but creates no group, and her tokens
/// only read; erin, listed nowhere, can only browse public repositories.
async fn participants_on_a_private_forge(forge: &Forge) {
    let carol_did = forge
        .identity
        .devnet
        .did("carol.test")
        .await
        .expect("carol");
    let joining = forge
        .gateway_participating(
            Readers::Owners,
            Readers::Listed(vec![carol_did.parse().expect("a DID")]),
        )
        .await;
    let carol = sign_in(&joining, "carol.test", "/", None).await.session();
    let erin = sign_in(&joining, "erin.test", "/", None).await.session();

    let (_, me, _) = call(
        &joining,
        As::Cookie(&carol),
        reqwest::Method::GET,
        "/-/api/me",
        None,
    )
    .await;
    assert_eq!(me["rights"], json!(["read", "participate"]), "{me}");
    assert_eq!(get(&joining, As::Cookie(&carol), "/-/api/tree").await, 200);
    assert_eq!(
        get(&joining, As::Cookie(&carol), "/-/api/tree/acme/api").await,
        200
    );
    assert_eq!(
        post(
            &joining,
            As::Cookie(&carol),
            "/-/api/tree",
            json!({"kind": "group", "slug": "carols"})
        )
        .await,
        403
    );
    assert_eq!(get(&joining, As::Cookie(&erin), "/-/api/tree").await, 200);

    // Her tokens only read: whatever scopes she asks for, a token acts with read and nothing more,
    // so participation stays with her own sessions.
    let (status, made, _) = call(
        &joining,
        As::Cookie(&carol),
        reqwest::Method::POST,
        "/-/api/tokens",
        Some(json!({"name": "ci", "scopes": ["read", "write"], "expires_in_days": 1})),
    )
    .await;
    assert_eq!(status, 201, "{made}");
    let token = made["secret"].as_str().expect("secret").to_owned();
    let (_, me, _) = call(
        &joining,
        As::Bearer(&token),
        reqwest::Method::GET,
        "/-/api/me",
        None,
    )
    .await;
    assert_eq!(me["rights"], json!(["read"]), "{me}");
}
