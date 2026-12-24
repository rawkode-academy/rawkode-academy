//! End-to-end workflow from a real Issues snapshot to a claim, review and deployment.
//! The test uses actual extension components, subscriptions, SQLite and gateway policies.

mod common;

use common::{Forge, PLAIN_MODULE, package};
use serde_json::{Value, json};

const BASE: &str = "/-/api/tree/acme/app/-";
const CONFIG: &str = r#"package tartan
extensions: "issues.tartan.rawkode.academy": version: "0.14.0"
extensions: "delivery.tartan.rawkode.academy": version: "0.1.2"
extensions: "reviews.tartan.rawkode.academy": version: "0.2.1"
"#;

fn route(extension: &str, kind: &str, operation: &str) -> String {
    format!("{BASE}/extensions/{extension}.tartan.rawkode.academy/{kind}/{operation}")
}

fn tool(extension: &str, operation: &str) -> String {
    route(extension, "tools", operation)
}

async fn push_web(forge: &Forge, config: &str) -> String {
    forge
        .push_files(
            "acme/app",
            &[
                ("cue.mod/module.cue", PLAIN_MODULE),
                ("tartan.cue", CONFIG),
                (
                    "projects/web/env.cue",
                    "package cuenv\nname: \"web\"\ndisplayName: \"Website\"\ngroup: \"Academy\"\n",
                ),
                ("projects/web/tartan.cue", config),
            ],
        )
        .await
}

async fn rendered(forge: &Forge, extension: &str, name: &str, body: Value) -> String {
    let doc = forge.ok(&route(extension, "render", name), body).await;
    assert_eq!(doc["v"], 2, "{doc}");
    doc.to_string()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs the first-party modules, CUE registries and Rivet engine; run scripts/e2e.sh"]
async fn planning_review_and_release_follow_their_sources() {
    let forge = Forge::start("delivery-test").await;
    for variable in ["TARTAN_REVIEWS_PACKAGE", "TARTAN_DELIVERY_PACKAGE"] {
        let package = package(variable);
        forge
            .modules
            .publish(&package, &package.manifest.raw, None)
            .await;
    }
    let report = forge.sync_extension_modules().await;
    assert_eq!(report.registered.len(), 4, "{report:?}");
    forge
        .ok("/-/api/tree", json!({"kind":"group","slug":"acme"}))
        .await;
    forge
        .ok("/-/api/tree/acme", json!({"kind":"repo","slug":"app"}))
        .await;
    let sha = forge.push_config("acme/app", Some(CONFIG)).await;
    forge
        .until_installed(
            "acme/app",
            &[
                "delivery.tartan.rawkode.academy@0.1.2",
                "issues.tartan.rawkode.academy@0.14.0",
                "reviews.tartan.rawkode.academy@0.2.1",
            ],
        )
        .await;

    let (status, visible) = forge.get(&format!("{BASE}/contributions")).await;
    assert_eq!(status, 200, "{visible}");
    assert!(visible.to_string().contains("change-reviews"), "{visible}");
    // The subscription must include the push which enabled Reviews.
    forge
        .until(
            "main tip",
            async || {
                forge
                    .post(&tool("reviews", "branches"), json!({"sha":sha}))
                    .await
                    .1
            },
            |v| v["branches"] == json!(["refs/heads/main"]),
        )
        .await;
    let issue = forge
        .ok(
            &tool("issues", "create"),
            json!({"title":"Ship Academy site"}),
        )
        .await;
    assert_eq!(issue["issue"]["number"], 1);
    let get = async || {
        forge
            .post(&tool("delivery", "get"), json!({"number":1}))
            .await
            .1
    };
    forge
        .until("issue projection", get, |v| v["work"]["version"] == 1)
        .await;
    let plan = json!({"number":1,"version":1,"priority":"urgent","milestone":"Launch","blocker":"Missing icons"});
    forge
        .ok(
            &route("delivery", "actions", "plan"),
            json!({"payload":plan}),
        )
        .await;
    let counts = forge.ok(&tool("delivery", "summary"), json!({})).await;
    assert_eq!(counts["blocked"], 1, "{counts}");
    let list = forge
        .ok(&tool("delivery", "list"), json!({"milestone":"Launch"}))
        .await;
    assert_eq!(list["work"][0]["priority"], "urgent", "{list}");
    let claim = json!({"number":1,"version":2});
    let claimed = forge.ok(&tool("delivery", "claim"), claim.clone()).await;
    assert!(
        claimed["work"]["owner"]["agent"]
            .as_str()
            .is_some_and(|a| a.starts_with("token:"))
    );
    let (status, _) = forge.post(&tool("delivery", "claim"), claim).await;
    assert_eq!(status, 409);
    let queue = rendered(&forge, "delivery", "delivery", json!({})).await;
    assert!(queue.contains("Ship Academy site"), "{queue}");
    let panel = rendered(
        &forge,
        "delivery",
        "issue-delivery",
        json!({"entity":{"kind":"issue","id":"1"}}),
    )
    .await;
    assert!(panel.contains("Missing icons"), "{panel}");

    let change = json!({"ref":sha,"entity":{"kind":"change","id":sha}});
    let panel = rendered(&forge, "reviews", "change-reviews", change).await;
    assert!(panel.contains("Request review"), "{panel}");
    let request =
        json!({"title":"Check the navigation","ref_name":"refs/heads/main","sha":sha,"issue":1});
    let result = forge.ok(&tool("reviews", "request"), request.clone()).await;
    let id = result["review"]["id"].as_str().expect("review id");
    let (status, _) = forge.post(&tool("reviews", "request"), request).await;
    assert_eq!(status, 409);
    let (status, _) = forge
        .post(
            &tool("reviews", "decide"),
            json!({"id":id,"version":1,"decision":"approve"}),
        )
        .await;
    assert_eq!(status, 403, "another account must approve");
    forge
        .ok(
            &tool("reviews", "comment"),
            json!({"id":id,"version":1,"body":"Check mobile too"}),
        )
        .await;
    let detail = rendered(&forge, "reviews", "review", json!({"route":id})).await;
    assert!(detail.contains("Check mobile too"), "{detail}");
    forge
        .until("linked review", get, |v| v["reviews"][0]["version"] == 2)
        .await;
    let detail = rendered(&forge, "delivery", "detail", json!({"route":"issue/1"})).await;
    assert!(detail.contains("Check the navigation"), "{detail}");

    let run = json!({"number":1,"version":3,"stage":"production","outcome":"success",
        "sha":sha,"url":"https://ci.example/runs/12"});
    let recorded = forge.ok(&tool("delivery", "report"), run.clone()).await;
    assert_eq!(recorded["changed"], true);
    let retry = forge.ok(&tool("delivery", "report"), run).await;
    assert_eq!(retry["changed"], false);
    let released = forge
        .ok(&tool("delivery", "list"), json!({"filter":"shipped"}))
        .await;
    assert_eq!(released["work"][0]["production"]["sha"], sha);

    forge.push_config("acme/app", Some(CONFIG)).await;
    let updated = forge
        .until("review superseded by push", get, |v| {
            v["reviews"][0]["state"] == "superseded"
        })
        .await;
    assert_eq!(
        updated["work"]["production"]["sha"], sha,
        "release evidence stays on the original commit"
    );
    let log = forge
        .get(&format!(
            "{BASE}/extensions/delivery.tartan.rawkode.academy/events"
        ))
        .await
        .1;
    assert_eq!(log["events"].as_array().map(Vec::len), Some(3), "{log}");
    assert_eq!(
        log["events"][2]["type"],
        "x.delivery.tartan.rawkode.academy.run.reported"
    );
    // Pilot configuration: the same extensions on a repository and one project.
    // Branch events belong to both, issue and review snapshots to their own scope.
    let project_sha = push_web(&forge, CONFIG).await;
    let scoped = |path: &str| path.replacen("/-/extensions/", "/-/projects/web/extensions/", 1);
    let heads = scoped(&tool("reviews", "heads"));
    let branch = forge
        .until(
            "project head",
            async || forge.post(&heads, json!({})).await.1,
            |v| v["heads"][0]["sha"] == project_sha,
        )
        .await;
    let seq = &branch["heads"][0]["seq"];
    let view = scoped(&route("reviews", "render", "review"));
    let selected = forge.ok(&view, json!({"route":format!("tip/{seq}")})).await;
    assert!(
        selected.to_string().contains("Request review"),
        "{selected}"
    );
    let project_issue = forge
        .ok(
            &scoped(&tool("issues", "create")),
            json!({"title":"Independent project work"}),
        )
        .await;
    assert_eq!(project_issue["issue"]["number"], 1, "{project_issue}");
    assert_eq!(project_issue["issue"]["key"], "#1");
    let reviewed = participant_review(&forge, &project_sha).await;
    let project_get = scoped(&tool("delivery", "get"));
    let project_work = forge
        .until(
            "project review",
            async || forge.post(&project_get, json!({"number":1})).await.1,
            |v| {
                v["reviews"][0]["id"] == reviewed["review"]["id"]
                    && v["reviews"][0]["state"] == "approved"
            },
        )
        .await;
    assert_eq!(project_work["work"]["title"], "Independent project work");
    assert!(project_work["work"]["production"].is_null());

    // Apply a prefix after both projections exist. No issue or review event is needed
    // to update their labels. The numeric links and work version must survive the change.
    let prefixed = format!(
        "{CONFIG}\nextensions: \"issues.tartan.rawkode.academy\": settings: prefix: \"WEB\"\n"
    );
    push_web(&forge, &prefixed).await;
    let issue_get = scoped(&tool("issues", "get"));
    let refreshed = forge
        .until(
            "applied project prefix",
            async || forge.post(&issue_get, json!({"number":1})).await.1,
            |v| v["issue"]["key"] == "WEB-1",
        )
        .await;
    assert_eq!(
        refreshed["issue"]["version"],
        project_issue["issue"]["version"]
    );
    let url = "/acme/app/-/p/web/x/issues.tartan.rawkode.academy/1";
    let review = forge
        .ok(&view, json!({"route":reviewed["review"]["id"]}))
        .await
        .to_string();
    assert!(review.contains("WEB-1") && review.contains(url), "{review}");
    let queue = forge
        .ok(&scoped(&route("delivery", "render", "delivery")), json!({}))
        .await
        .to_string();
    assert!(
        queue.contains("WEB-1 Independent project work") && queue.contains("issue/1"),
        "{queue}"
    );
    let doc = forge
        .ok(
            &scoped(&route("delivery", "render", "detail")),
            json!({"route":"issue/1"}),
        )
        .await
        .to_string();
    assert!(
        doc.contains("/acme/app/-/p/web/x/reviews.tartan.rawkode.academy/"),
        "{doc}"
    );
    assert!(
        doc.contains("WEB-1 Independent project work") && doc.contains(url),
        "{doc}"
    );
    let current = forge.ok(&project_get, json!({"number":1})).await;
    assert_eq!(current["work"]["version"], project_work["work"]["version"]);
    let original = get().await;
    assert_eq!(
        original["reviews"].as_array().map(Vec::len),
        Some(1),
        "{original}"
    );
    assert_eq!(original["reviews"][0]["id"], id);
    assert_eq!(original["work"]["production"]["sha"], sha);
    one_tool_agent(&forge, &project_work["work"]["version"]).await;
    forge.stop().await;
}

/// Academy has one writer. A contributor can approve a nominated request without
/// being granted forge administration. Another participant cannot take their place.
async fn participant_review(forge: &Forge, sha: &str) -> Value {
    use tartan_config::deployment::Readers;
    let base = forge
        .gateway_participating(Readers::SignedIn, Readers::SignedIn)
        .await;
    let session = async |name: &str| {
        let did = forge
            .identity
            .devnet
            .did(name)
            .await
            .expect("test identity");
        common::cli_session(forge, &did).await
    };
    let bob = session("bob.test").await;
    let carol = session("carol.test").await;
    let get = async |token: &str, path: &str| -> Value {
        forge
            .http
            .get(format!("{base}{path}"))
            .bearer_auth(token)
            .send()
            .await
            .expect("gateway")
            .error_for_status()
            .expect("read")
            .json()
            .await
            .expect("json")
    };
    let me = get(&bob, "/-/api/me").await;
    assert_eq!(me["rights"], json!(["read", "participate"]));
    let scoped = |path: &str| path.replacen("/-/extensions/", "/-/projects/web/extensions/", 1);
    let ask = scoped(&tool("reviews", "request"));
    let reviewed = forge.ok(&ask,
        json!({"title":"Only for Website","sha":sha,"ref_name":"refs/heads/main","issue":1,"reviewer":me["account"]})).await;
    let review = &reviewed["review"];
    assert_eq!(review["reviewer"], me["account"]);
    let id = &review["id"];
    let call = async |token: &str, path: &str, args: Value| {
        forge
            .http
            .post(format!("{base}{path}"))
            .bearer_auth(token)
            .json(&args)
            .send()
            .await
            .expect("gateway")
    };
    let mine = scoped(&route("reviews", "render", "review"));
    let queue = call(&bob, &mine, json!({"route":"mine"}))
        .await
        .json::<Value>()
        .await
        .expect("render");
    assert!(queue.to_string().contains("Only for Website"), "{queue}");
    let decision = scoped(&tool("reviews", "decide"));
    let args = json!({"id":id,"version":1,"decision":"approve"});
    assert_eq!(
        call(&carol, &decision, args.clone())
            .await
            .status()
            .as_u16(),
        403
    );
    assert_eq!(call(&bob, &ask, json!({})).await.status().as_u16(), 403);
    let answer = call(&bob, &decision, args).await;
    let status = answer.status();
    let answer: Value = answer.json().await.expect("decision");
    assert_eq!(status.as_u16(), 200, "{answer}");
    assert_eq!(answer["review"]["state"], "approved");
    let owner = common::cli_session(forge, &forge.identity.owner).await;
    for (token, event) in [(&bob, "created"), (&owner, "updated")] {
        let kind = format!("x.reviews.tartan.rawkode.academy.review.{event}");
        let page = forge
            .until(
                "review inbox",
                async || get(token, "/-/api/notifications").await,
                |v| {
                    v["notifications"].as_array().is_some_and(|ns| {
                        ns.iter()
                            .any(|n| n["type"] == kind && &n["data"]["id"] == id)
                    })
                },
            )
            .await;
        let notifications = page["notifications"].as_array().expect("notifications");
        assert_eq!(
            notifications
                .iter()
                .filter(|n| &n["data"]["id"] == id
                    && n["repo_path"] == "acme/app"
                    && n["data"]["project"] == "web"
                    && n["data"]["extension"] == "reviews.tartan.rawkode.academy"
                    && n["data"].get("notify").is_none()
                    && n["data"].get("sha").is_none())
                .count(),
            1,
            "{page}"
        );
    }
    assert!(
        !get(&carol, "/-/api/notifications")
            .await
            .to_string()
            .contains("Only for Website")
    );
    reviewed
}

/// Exercise the raw gateway, independently of MCP's own write allowlist.
async fn one_tool_agent(forge: &Forge, version: &Value) {
    const TOKENS: &str = "/-/api/tokens";
    let session = common::cli_session(forge, &forge.identity.owner).await;
    let url = |path: &str| format!("{}{path}", forge.base);
    let scoped = |path: &str| path.replacen("/-/extensions/", "/-/projects/web/extensions/", 1);
    let catalogue = format!("{BASE}/projects/web/tools");
    let (_, tools) = forge.get(&catalogue).await;
    let claim = tools
        .as_array()
        .expect("catalogue")
        .iter()
        .find(|t| t["extension"] == "delivery.tartan.rawkode.academy" && t["name"] == "claim")
        .expect("claim tool");
    grant_with_cli(forge, claim["pin"].as_str().expect("installation pin")).await;
    let grant = json!({"project":"web", "extension":claim["extension"], "tool":"claim", "pin":claim["pin"]});
    let spec = json!({"name":"web triage","repos":["acme/app"],"scopes":["read"],
        "tool_grant":grant,"expires_in_days":1});
    let mint = async |body: &Value| {
        forge
            .http
            .post(url(TOKENS))
            .bearer_auth(&session)
            .json(body)
            .send()
            .await
            .expect("mint")
    };
    for (field, value, status) in [
        ("scopes", json!(["read", "write"]), 400),
        ("repos", json!(["acme/*"]), 400),
        (
            "tool_grant",
            json!({"pin":"old.digest", "project":"web","extension":claim["extension"],"tool":"claim"}),
            409,
        ),
        (
            "tool_grant",
            json!({"pin":claim["pin"], "project":"web","extension":claim["extension"],"tool":"get"}),
            400,
        ),
    ] {
        let mut bad = spec.clone();
        bad[field] = value;
        assert_eq!(mint(&bad).await.status().as_u16(), status, "{bad}");
    }
    let created = mint(&spec).await;
    assert_eq!(created.status().as_u16(), 201);
    let created: Value = created.json().await.expect("new token");
    assert_eq!(created["token"]["tool_grant"], grant);
    let token = created["secret"].as_str().expect("secret shown once");
    let listing: Value = forge
        .http
        .get(url(TOKENS))
        .bearer_auth(&session)
        .send()
        .await
        .expect("list")
        .json()
        .await
        .expect("tokens");
    assert!(!listing.to_string().contains(token));
    assert!(
        listing
            .as_array()
            .expect("tokens")
            .iter()
            .any(|t| t["tool_grant"] == grant)
    );
    let get = async |path: &str| {
        forge
            .http
            .get(url(path))
            .bearer_auth(token)
            .send()
            .await
            .expect("get")
    };
    let post = async |path: &str, payload: &Value| {
        forge
            .http
            .post(url(path))
            .bearer_auth(token)
            .json(payload)
            .send()
            .await
            .expect("post")
    };
    for (path, mutations) in [(catalogue, 1), (format!("{BASE}/tools"), 0)] {
        let tools: Value = get(&path).await.json().await.expect("catalogue");
        let tools = tools.as_array().expect("descriptors");
        assert!(tools.iter().any(|t| t["access"] == "read"));
        assert_eq!(
            tools.iter().filter(|t| t["access"] != "read").count(),
            mutations
        );
        assert_eq!(tools.contains(claim), mutations == 1);
    }
    let path = scoped(&tool("delivery", "claim"));
    let body = json!({"number":1,"version":version});
    for denied in [
        tool("delivery", "claim"),
        scoped(&tool("delivery", "release")),
        scoped(&route("delivery", "actions", "claim")),
        format!("{path}?read_only=true"),
        TOKENS.to_owned(),
        "/-/api/imports".to_owned(),
    ] {
        let response = post(&denied, &body).await;
        assert_eq!(response.status().as_u16(), 403, "{denied}");
    }
    let stale = post(&format!("{path}?tool_pin=wrong.digest"), &body).await;
    assert_eq!(stale.status().as_u16(), 409);
    let response = post(&path, &body).await;
    assert_eq!(response.status().as_u16(), 200);
    let claimed: Value = response.json().await.expect("claimed");
    let id = created["token"]["id"].as_str().expect("id");
    assert_eq!(claimed["work"]["owner"]["agent"], format!("token:{id}"));
    let revoked = forge
        .http
        .delete(url(&format!("{TOKENS}/{id}")))
        .bearer_auth(session)
        .send()
        .await
        .expect("revoked");
    assert_eq!(revoked.status().as_u16(), 204);
    assert_eq!(get(&format!("{BASE}/tools")).await.status().as_u16(), 401);
}

/// A person grants access through their CLI session. The agent receives only the
/// short-lived token. A stale pin must fail before exposing any credential.
async fn grant_with_cli(forge: &Forge, pin: &str) {
    use common::tt::{Answer, Machine, tt_binary};

    let laptop = Machine::new(&tt_binary(), forge);
    let session = common::sign_in_oidc(&forge.base, "alice", "/", None)
        .await
        .session();
    let login = laptop
        .login(
            &["login", "--forge", &forge.base, "--no-open", "--no-signing"],
            vec![Answer::Forge {
                base: &forge.base,
                session: &session,
                approve: true,
            }],
        )
        .await;
    assert!(
        login.status.success(),
        "{}",
        String::from_utf8_lossy(&login.stderr)
    );
    let grant = |expected: &str| {
        laptop.run(
            &[
                "token",
                "grant",
                "acme/app",
                "delivery.tartan.rawkode.academy/claim",
                "--name",
                "cli-grant",
                "--project",
                "web",
                "--pin",
                expected,
            ],
            None,
        )
    };
    let stale = grant("wrong.digest");
    assert!(!stale.status.success());
    assert!(!String::from_utf8_lossy(&stale.stdout).contains("tartan_pat_"));
    let output = grant(pin);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let printed = String::from_utf8_lossy(&output.stdout);
    assert_eq!(printed.matches("tartan_pat_").count(), 1);
    let token = printed
        .lines()
        .find(|line| line.starts_with("tartan_pat_"))
        .expect("one token");
    let list = laptop.run(&["token", "list"], None);
    let shown = String::from_utf8_lossy(&list.stdout);
    assert!(list.status.success() && !shown.contains(token));
    assert!(shown.contains("delivery.tartan.rawkode.academy/claim on acme/app (project web)"));
    let me: Value = forge
        .http
        .get(format!("{}/-/api/me", forge.base))
        .bearer_auth(token)
        .send()
        .await
        .expect("me")
        .json()
        .await
        .expect("json");
    assert_eq!(me["rights"], json!(["read"]));
    let id = printed.split_whitespace().nth(2).expect("token id");
    assert!(laptop.run(&["token", "revoke", id], None).status.success());
}
