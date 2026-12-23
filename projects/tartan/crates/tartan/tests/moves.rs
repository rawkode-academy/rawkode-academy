//! Renaming and moving groups and repositories: what keeps working, what is refused, and that a
//! move which stops at any step goes on from there.
//!
//! Needs a Rivet engine binary: set `RIVET_ENGINE_BINARY_PATH` (see `scripts/e2e.sh`).

mod common;

use std::sync::Arc;

use common::Forge;
use reqwest::Method;
use serde_json::{Value, json};
use tartan_forge::ci::{FakeRunnerBackend, FakeScript};
use tartan_forge::faults;

/// Every step a move can stop at.
const STEPS: [&str; 8] = [
    "waited",
    "detach",
    "dissolve",
    "attach",
    "relocate",
    "tokens",
    "placements",
    "release",
];

/// A forge with its owner signed in to the web.
struct Moves {
    forge: Forge,
    runner: Arc<FakeRunnerBackend>,
    cookie: String,
}

impl Moves {
    async fn send(&self, method: Method, path: &str, body: Option<Value>) -> (u16, Value) {
        let mut request = self
            .forge
            .http
            .request(method, format!("{}/-/api/{path}", self.forge.base))
            .header("cookie", &self.cookie)
            .header("origin", &self.forge.base);
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = request.send().await.expect("the gateway answers");
        let status = response.status().as_u16();
        let text = response.text().await.expect("a body");
        (
            status,
            serde_json::from_str(&text).unwrap_or(Value::String(text)),
        )
    }

    async fn preview(&self, from: &str, to: &str) -> (u16, Value) {
        let body = json!({"from": from, "to": to});
        self.send(Method::POST, "moves/preview", Some(body)).await
    }

    async fn start(&self, from: &str, to: &str) -> String {
        let body = json!({"from": from, "to": to});
        let (status, started) = self.send(Method::POST, "moves", Some(body)).await;
        assert_eq!(status, 202, "{from} to {to}: {started}");
        started["id"].as_str().expect("an id").to_owned()
    }

    async fn ends(&self, id: &str, state: &str) -> Value {
        let read = async || self.send(Method::GET, &format!("moves/{id}"), None).await.1;
        self.forge
            .until("the move ends", read, |m| m["state"] == state)
            .await
    }

    /// The attempts at building the commit whose id is `digit` over and over.
    fn attempts(&self, digit: char) -> Vec<String> {
        let mut calls = self.runner.create_calls();
        calls.retain(|call| call.head_sha.starts_with(&digit.to_string().repeat(40)));
        calls.into_iter().map(|call| call.attempt_id).collect()
    }

    /// Waits until the move `id` has held new builds and waits for one that runs.
    async fn holds(&self, id: &str) {
        let read = async || self.send(Method::GET, &format!("moves/{id}"), None).await.1;
        let holds = |m: &Value| m["state"] == "waiting" && m["builds"] == 1;
        self.forge.until("it waits for a build", read, holds).await;
    }

    async fn moves(&self, from: &str, to: &str) {
        let id = self.start(from, to).await;
        self.ends(&id, "done").await;
        assert_eq!(self.node(from).await.0, 404, "{from} is free");
        assert_eq!(self.node(to).await.0, 200, "{to} is there");
    }

    /// Moves a node below its own old address, where a group is then.
    async fn moves_within(&self, from: &str, to: &str) {
        let id = self.start(from, to).await;
        self.ends(&id, "done").await;
        let (status, group) = self.node(from).await;
        assert_eq!((status, &group["kind"]), (200, &json!("group")));
    }

    async fn node(&self, path: &str) -> (u16, Value) {
        self.forge.get(&format!("/-/api/tree/{path}")).await
    }

    async fn id(&self, path: &str) -> Value {
        let (status, node) = self.node(path).await;
        assert_eq!(status, 200, "{path}: {node}");
        assert_eq!(node["path"], path);
        node["id"].clone()
    }

    /// Creates a group or repository and answers its id.
    async fn create(&self, kind: &str, path: &str) -> Value {
        let (parent, slug) = path.rsplit_once('/').unwrap_or(("", path));
        let at = format!("/-/api/tree/{parent}");
        let body = json!({"kind": kind, "slug": slug});
        self.forge.ok(at.trim_end_matches('/'), body).await["id"].clone()
    }

    /// Asks for a build of a branch; a newer one of the same branch would end it.
    async fn builds(&self, path: &str, branch: &str, sha: &str) -> (u16, Value) {
        let body = json!({
            "project": "web",
            "pipeline": "ci",
            "ref_name": format!("refs/heads/{branch}"),
            "head_sha": sha,
            "no_base_reason": "manual",
        });
        let at = format!("/-/api/tree/{path}/-/ci/dispatch");
        self.forge.post(&at, body).await
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn groups_and_repositories_move() {
    let runner = Arc::new(FakeRunnerBackend::new());
    let forge = Forge::start_with_runner("moves-test", runner.clone()).await;
    let (status, body) = forge
        .put("/-/api/subscribers/audit", json!({"pattern": ">"}))
        .await;
    assert_eq!(status, 204, "{body}");
    let user = forge.identity.owner.clone();
    let session = owner_session(&forge, &user).await;
    let moves = Moves {
        forge,
        runner,
        cookie: format!("tartan_session={session}"),
    };

    only_an_owner_in_a_browser_moves(&moves).await;
    a_repository_is_renamed_and_moved(&moves).await;
    a_repository_becomes_a_group_and_back(&moves).await;
    a_group_takes_everything_with_it(&moves).await;
    some_addresses_are_refused(&moves).await;
    a_move_waits_for_builds(&moves).await;
    a_stopped_move_goes_on(&moves).await;

    moves.forge.stop().await;
}

/// Signs the owner in as a browser does.
async fn owner_session(forge: &Forge, owner: &str) -> String {
    let user = owner.rsplit(':').next().expect("a subject");
    common::sign_in_oidc(&forge.base, user, "/", None)
        .await
        .session()
}

async fn only_an_owner_in_a_browser_moves(moves: &Moves) {
    let forge = &moves.forge;
    moves.create("repo", "secret").await;
    let body = json!({"from": "secret", "to": "public"});
    let cli = common::cli_session(forge, &forge.identity.owner).await;
    for bearer in [&forge.token, &cli] {
        for path in ["moves", "moves/preview"] {
            let answer = forge
                .http
                .post(format!("{}/-/api/{path}", forge.base))
                .bearer_auth(bearer)
                .json(&body)
                .send()
                .await
                .expect("answers");
            assert_eq!(answer.status().as_u16(), 403);
            let text = answer.text().await.expect("a body");
            assert!(text.contains("signed in to the web"), "{text}");
        }
    }
    let nobody = forge.http.post(format!("{}/-/api/moves", forge.base));
    let answer = nobody.json(&body).send().await.expect("answers");
    assert_eq!(answer.status().as_u16(), 401);
    moves.id("secret").await;
}

async fn a_repository_is_renamed_and_moved(moves: &Moves) {
    let forge = &moves.forge;
    moves.create("group", "cuenv").await;
    let id = moves.create("repo", "cuenv/cuenv").await;
    let location = forge.location("cuenv/cuenv").await;
    let sha = forge.push_config("cuenv/cuenv", None).await;
    let (status, made) = moves
        .send(
            Method::POST,
            "tokens",
            Some(json!({
                "name": "ci",
                "scopes": ["read"],
                "repos": ["cuenv/cuenv"],
                "expires_in_days": 1,
            })),
        )
        .await;
    assert_eq!(status, 201, "{made}");
    let placement = json!({"target": "repo/cuenv/cuenv", "pool": "default"});
    let (status, body) = forge.put("/-/api/placements", placement).await;
    assert_eq!(status, 204, "{body}");

    let read = async || moves.preview("cuenv/cuenv", "cuenv/monorepo").await.1;
    let preview = forge
        .until("the push was built", read, |p| p["builds"] == 0)
        .await;
    assert_eq!(
        preview,
        json!({
            "changes": [{"kind": "repo", "from": "cuenv/cuenv", "to": "cuenv/monorepo"}],
            "creates": [],
            "removes": [],
            "builds": 0,
        })
    );
    assert_eq!(moves.id("cuenv/cuenv").await, id, "a preview does nothing");

    moves.moves("cuenv/cuenv", "cuenv/monorepo").await;
    assert_eq!(moves.id("cuenv/monorepo").await, id);
    assert_eq!(forge.location("cuenv/monorepo").await, location);
    assert_eq!(forge.head("cuenv/cuenv"), Some(sha));
    let (_, node) = moves.node("cuenv/monorepo").await;
    let clone_url = format!("{}/cuenv/monorepo.git", forge.base);
    assert_eq!(node["clone_url"], clone_url);
    let (_, tokens) = moves.send(Method::GET, "tokens", None).await;
    assert!(tokens.to_string().contains("cuenv/monorepo"), "{tokens}");
    let (_, placed) = forge.get("/-/api/placements/repo/cuenv/monorepo").await;
    assert_eq!(placed, "default");

    // Missing groups are made, and the old one stays although it is empty.
    let (_, preview) = moves.preview("cuenv/monorepo", "tools/build/cuenv").await;
    assert_eq!(preview["creates"], json!(["tools", "tools/build"]));
    moves.moves("cuenv/monorepo", "tools/build/cuenv").await;
    assert_eq!(moves.id("tools/build/cuenv").await, id);
    assert_eq!(moves.node("cuenv").await.1["children"], json!([]));

    // The old address is free for something else, and stays recorded.
    let other = moves.create("repo", "cuenv/cuenv").await;
    assert_ne!(other, id);
    let seen = forge
        .until(
            "both moves are told",
            async || {
                let mut events = forge.received("audit").await;
                events.retain(|e| e["type"] == "repo.moved");
                Value::from(events)
            },
            |events| events.as_array().is_some_and(|e| e.len() == 2),
        )
        .await;
    assert_eq!(seen[0]["data"]["from"], "cuenv/cuenv");
    assert_eq!(seen[0]["data"]["path"], "cuenv/monorepo");
    assert_eq!(seen[0]["data"]["repo_id"], id);
    assert!(seen[0]["data"]["by"].is_string(), "{seen}");
}

async fn a_repository_becomes_a_group_and_back(moves: &Moves) {
    let id = moves.create("repo", "academy").await;
    let (_, preview) = moves.preview("academy", "academy/monorepo").await;
    assert_eq!(preview["creates"], json!(["academy"]), "{preview}");
    moves.moves_within("academy", "academy/monorepo").await;
    assert_eq!(moves.id("academy/monorepo").await, id);
    let (_, group) = moves.node("academy").await;
    assert_eq!(group["kind"], "group");

    // Back again: the group holds nothing else, so it goes.
    let (_, preview) = moves.preview("academy/monorepo", "academy").await;
    assert_eq!(preview["removes"], json!(["academy"]), "{preview}");
    moves.moves("academy/monorepo", "academy").await;
    assert_eq!(moves.id("academy").await, id);
    assert_eq!(moves.node("academy").await.1["kind"], "repo");

    // And once more, further down, now with something beside it, which keeps the group.
    moves.moves_within("academy", "academy/code/monorepo").await;
    moves.create("repo", "academy/code/notes").await;
    let (status, refusal) = moves.preview("academy/code/monorepo", "academy").await;
    assert_eq!(status, 409, "{refusal}");
    assert!(refusal.to_string().contains("academy/code"), "{refusal}");
    assert_eq!(moves.id("academy/code/monorepo").await, id);
}

async fn a_group_takes_everything_with_it(moves: &Moves) {
    let group = moves.create("group", "korora").await;
    moves.create("group", "korora/apps").await;
    let repo = moves.create("repo", "korora/apps/rockhopper").await;
    moves.create("repo", "korora/site").await;
    let (_, preview) = moves.preview("korora", "applications/korora").await;
    assert_eq!(
        preview["changes"].as_array().map(Vec::len),
        Some(4),
        "{preview}"
    );
    moves.moves("korora", "applications/korora").await;
    assert_eq!(moves.id("applications/korora").await, group);
    assert_eq!(moves.id("applications/korora/apps/rockhopper").await, repo);
    moves.id("applications/korora/site").await;
    assert_eq!(moves.node("korora/apps/rockhopper").await.0, 404);
    // What is created below it afterwards is at the new address.
    moves
        .create("repo", "applications/korora/apps/antarctical")
        .await;
    moves
        .moves("applications/korora/apps", "applications/apps")
        .await;
    assert_eq!(moves.id("applications/apps/rockhopper").await, repo);
    moves.moves("applications/korora", "korora").await;
    assert_eq!(moves.id("korora").await, group);
}

async fn some_addresses_are_refused(moves: &Moves) {
    moves.create("group", "one").await;
    moves.create("group", "one/two").await;
    moves.create("repo", "one/repo").await;
    let long = "a".repeat(64);
    let deep = [long.as_str(); 16].join("/");
    for (from, to, status) in [
        ("one/repo", "one/two", 409),
        ("one", "one/two/one", 400),
        ("one", "one", 400),
        ("one/two", "one/repo/two", 400),
        ("one/two", "one/Not Valid", 400),
        ("one", "", 400),
        ("", "one/top", 400),
        ("one", deep.as_str(), 400),
        ("one/nothing", "one/something", 404),
        ("one/repo/below", "one/something", 404),
    ] {
        let (found, preview) = moves.preview(from, to).await;
        assert_eq!(found, status, "{from} to {to}: {preview}");
        let body = json!({"from": from, "to": to});
        let (found, answer) = moves.send(Method::POST, "moves", Some(body)).await;
        assert_eq!(found, status, "{from} to {to}: {answer}");
        assert_eq!(answer, preview);
    }
    let (_, active) = moves.send(Method::GET, "moves/active", None).await;
    assert_eq!(active, json!({"move": null}));
}

async fn a_move_waits_for_builds(moves: &Moves) {
    let forge = &moves.forge;
    moves.runner.set_default_script(FakeScript::Hanging);
    moves.create("group", "builds").await;
    let id = moves.create("repo", "builds/app").await;
    let (status, run) = moves.builds("builds/app", "main", &"a".repeat(40)).await;
    assert!((200..300).contains(&status), "{run}");
    let running = async || Value::from(moves.attempts('a').len());
    forge.until("a build runs", running, |n| *n == 1).await;

    let (_, preview) = moves.preview("builds/app", "builds/web").await;
    assert_eq!(preview["builds"], 1, "{preview}");
    let first = moves.start("builds/app", "builds/web").await;
    moves.holds(&first).await;

    // One at a time; the new address is kept free, and nothing that moves is deleted.
    let (status, refusal) = moves.preview("one", "uno").await;
    assert_eq!(status, 409, "{refusal}");
    let (status, taken) = forge
        .post("/-/api/tree/builds", json!({"kind": "repo", "slug": "web"}))
        .await;
    assert_eq!(status, 409, "{taken}");
    for path in ["builds/app", "builds"] {
        let at = format!("/-/api/tree/{path}");
        let (status, refusal) = forge.send(Method::DELETE, &at, None).await;
        assert_eq!(status, 409, "{path}: {refusal}");
        assert!(refusal.to_string().contains("is moving"), "{refusal}");
    }

    // Called off, everything is as it was, and builds go on.
    let (status, _) = moves
        .send(Method::DELETE, &format!("moves/{first}"), None)
        .await;
    assert_eq!(status, 200);
    moves.ends(&first, "cancelled").await;
    assert_eq!(moves.id("builds/app").await, id);
    moves.create("repo", "builds/web").await;

    // The next move holds the build that is asked for meanwhile, and starts it afterwards.
    let second = moves.start("builds/app", "builds/site").await;
    moves.holds(&second).await;
    let (status, run) = moves.builds("builds/app", "next", &"b".repeat(40)).await;
    assert!((200..300).contains(&status), "{run}");
    tokio::time::sleep(std::time::Duration::from_secs(3)).await;
    assert_eq!(moves.attempts('b').len(), 0, "the new build waits");
    assert_eq!(moves.id("builds/app").await, id);
    let attempt = moves.attempts('a')[0].clone();
    let pass = FakeScript::Pass { tasks: Vec::new() };
    assert!(moves.runner.complete_attempt(&attempt, pass));
    moves.ends(&second, "done").await;
    assert_eq!(moves.id("builds/site").await, id);
    let created = async || Value::from(moves.attempts('b').len());
    forge
        .until("the held build runs", created, |n| *n == 1)
        .await;
    let (status, _) = moves
        .send(Method::DELETE, &format!("moves/{second}"), None)
        .await;
    assert_eq!(status, 409, "it moved already");
}

async fn a_stopped_move_goes_on(moves: &Moves) {
    moves.create("repo", "pinguin").await;
    moves.create("group", "birds").await;
    let id = moves.create("repo", "birds/pinguin").await;
    let mut at = "birds/pinguin".to_owned();
    for (index, step) in STEPS.iter().enumerate() {
        // By turns into a group with its own name, and out of it again.
        let to = if index % 2 == 0 {
            format!("{at}/code")
        } else {
            at.rsplit_once('/').expect("below a group").0.to_owned()
        };
        faults::arm("forge", step);
        let started = moves.start(&at, &to).await;
        moves.ends(&started, "done").await;
        assert!(faults::armed().is_empty(), "it stopped at {step}");
        assert_eq!(moves.id(&to).await, id, "after stopping at {step}");
        at = to;
    }
    assert_eq!(at, "birds/pinguin");
    let (_, birds) = moves.node("birds").await;
    assert_eq!(birds["children"].as_array().map(Vec::len), Some(1));
    // Nothing is kept or held any more.
    moves.create("repo", "birds/code").await;
    let events = moves.forge.received("audit").await;
    let told = events
        .iter()
        .filter(|e| e["type"] == "repo.moved" && e["data"]["repo_id"] == id)
        .count();
    assert_eq!(told, STEPS.len(), "each move is told once");
}
