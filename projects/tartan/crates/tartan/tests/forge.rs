//! The forge end to end over HTTP, with the real Rivet engine and a fake Git host.
//!
//! Needs a Rivet engine binary: set `RIVET_ENGINE_BINARY_PATH` (see `scripts/e2e.sh`).

mod common;

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::Result;
use async_trait::async_trait;
use hmac::{Hmac, Mac};
use rivetkit::{EngineSpawnMode, Registry, ServeConfig};
use serde_json::{Value, json};
use sha2::Sha256;
use tartan::{GatewayState, RegistryStore, router};
use tartan_forge::{
    Extensions, GitBrowser, GitObjectReader, GitRepoAdmin, GitTreeReader, Services, SystemClock,
    install_services, register_actors,
};
use tokio_util::sync::CancellationToken;

const WEBHOOK_SECRET: &[u8] = b"test-webhook-secret";
/// Where `rivetkit::test::setup` runs the engine.
const ENGINE: &str = "http://127.0.0.1:6420";
const DEADLINE: Duration = Duration::from_secs(60);
/// The owner's access token, minted once the identity actor runs.
static TOKEN: std::sync::OnceLock<String> = std::sync::OnceLock::new();

fn token() -> &'static str {
    TOKEN.get().expect("the token is minted before any request")
}

#[derive(Default)]
struct FakeGitHost {
    created: Mutex<Vec<String>>,
    deleted: Mutex<Vec<String>>,
}

#[async_trait]
impl GitRepoAdmin for FakeGitHost {
    async fn create_repo(&self, owner: &str, name: &str) -> Result<()> {
        self.created
            .lock()
            .expect("the lock is never poisoned")
            .push(format!("{owner}/{name}"));
        Ok(())
    }

    async fn delete_repo(&self, owner: &str, name: &str) -> Result<()> {
        self.deleted
            .lock()
            .expect("the lock is never poisoned")
            .push(format!("{owner}/{name}"));
        Ok(())
    }

    fn clone_url(&self, owner: &str, name: &str) -> String {
        format!("http://git.test/{owner}/{name}.git")
    }
}

#[async_trait]
impl GitTreeReader for FakeGitHost {
    async fn list_dir(
        &self,
        _owner: &str,
        _name: &str,
        _rev: &str,
        _path: &str,
    ) -> Result<Option<Vec<tartan_config::DirEntry>>> {
        Ok(None)
    }

    async fn read_file(
        &self,
        _owner: &str,
        _name: &str,
        _rev: &str,
        _path: &str,
    ) -> Result<Option<Vec<u8>>> {
        Ok(None)
    }
}

#[async_trait]
impl GitObjectReader for FakeGitHost {
    // This host stores no objects, so a signature check gives up at once.
    async fn read_new_objects(
        &self,
        _owner: &str,
        _name: &str,
        new: &str,
        hidden: &[String],
        limit: usize,
        skip: &(dyn for<'s> Fn(&'s str) -> bool + Send + Sync),
    ) -> Result<tartan_forge::Walk> {
        tartan_forge::MemoryObjects::default().read_new_objects(new, hidden, limit, skip)
    }

    async fn is_ancestor(
        &self,
        _owner: &str,
        _name: &str,
        ancestor: &str,
        head: &str,
    ) -> Result<bool> {
        tartan_forge::MemoryObjects::default().is_ancestor(ancestor, head)
    }
}

impl GitBrowser for FakeGitHost {}

struct Forge {
    base: String,
    http: reqwest::Client,
}

impl Forge {
    async fn call(&self, method: reqwest::Method, path: &str, body: Option<Value>) -> (u16, Value) {
        let mut request = self
            .http
            .request(method, format!("{}{path}", self.base))
            .bearer_auth(token());
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = request.send().await.expect("the gateway answers");
        let status = response.status().as_u16();
        let text = response.text().await.expect("a body");
        let value = serde_json::from_str(&text).unwrap_or(Value::String(text));
        (status, value)
    }

    async fn post(&self, path: &str, body: Value) -> (u16, Value) {
        self.call(reqwest::Method::POST, path, Some(body)).await
    }

    async fn put(&self, path: &str, body: Value) -> (u16, Value) {
        self.call(reqwest::Method::PUT, path, Some(body)).await
    }

    async fn get(&self, path: &str) -> (u16, Value) {
        self.call(reqwest::Method::GET, path, None).await
    }

    async fn delete(&self, path: &str) -> (u16, Value) {
        self.call(reqwest::Method::DELETE, path, None).await
    }

    async fn post_hook(&self, body: &[u8], signature: &str) -> u16 {
        self.http
            .post(format!("{}/-/hooks/git-host", self.base))
            .header("x-walgit-signature", signature)
            .body(body.to_vec())
            .send()
            .await
            .expect("the gateway answers")
            .status()
            .as_u16()
    }

    /// Every event subscriber `name` has received, once `done` holds for them.
    async fn received_until(&self, name: &str, done: impl Fn(&[Value]) -> bool) -> Vec<Value> {
        let start = Instant::now();
        loop {
            let (status, body) = self
                .get(&format!("/-/api/subscribers/{name}/events?limit=500"))
                .await;
            assert_eq!(status, 200, "{body}");
            let events: Vec<Value> = body
                .as_array()
                .expect("a list")
                .iter()
                .map(|received| received["event"].clone())
                .collect();
            if done(&events) {
                return events;
            }
            assert!(
                start.elapsed() < DEADLINE,
                "subscriber {name} received only {events:#?}"
            );
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }
}

fn types(events: &[Value]) -> Vec<String> {
    events
        .iter()
        .map(|event| event["type"].as_str().unwrap_or_default().to_owned())
        .collect()
}

fn sign(body: &[u8]) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(WEBHOOK_SECRET).expect("any key length");
    mac.update(body);
    format!("sha256={}", hex::encode(mac.finalize().into_bytes()))
}

fn ref_event(repo: &str, seq: &str, name: &str, old: &str, new: &str) -> Value {
    json!({
        "action": if old.bytes().all(|b| b == b'0') { "create" } else { "update" },
        "ref_type": "branch",
        "ref_name": name,
        "old": old,
        "new": new,
        "pusher": "alice",
        "correlation_id": "c1",
        "repo": repo,
        "_walgit": {"schema_version": 1, "seq": seq, "entry_kind": "push", "request_id": "r1"}
    })
}

/// One engine and one gateway for every scenario, which run in order.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn forge_end_to_end() {
    let git_host = Arc::new(FakeGitHost::default());
    // The test engine keeps its data between runs, so each run is a new forge.
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("after 1970")
        .as_nanos();
    let store: Arc<dyn object_store::ObjectStore> = Arc::new(object_store::memory::InMemory::new());
    let extensions = Arc::new(Extensions::new(
        tartan_extensions::ExtensionRuntime::new().expect("runtime"),
        store.clone(),
    ));
    let identity = common::IdentityWorld::start().await;
    // Bound first: clone URLs are under the gateway's address.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let base = format!("http://{}", listener.local_addr().expect("address"));
    install_services(Services {
        inventory_repository: None,
        public_url: base.clone(),
        extensions: extensions.clone(),
        forge_id: format!("test-{nanos}"),
        git_host: git_host.clone(),
        clock: Arc::new(SystemClock),
        owners: identity.owners(),
        readers: tartan_config::deployment::Readers::default(),
        participants: Default::default(),
        resolver: identity.resolver.clone(),
        identity_limits: tartan_forge::IdentityLimits::default(),
        objects: store.clone(),
        state_dir: std::env::temp_dir().join(format!("tartan-forge-test-{nanos}")),
        branch_updater: Arc::new(tartan_forge::NoBranchUpdates),
        remotes: Arc::new(tartan_forge::NoRemotes),
        ci_runner: Arc::new(tartan_forge::ci::DisabledRunnerBackend),
        ci_config: None,
    })
    .expect("installed once");
    // The deployment lists no modules until a test syncs some.
    extensions.set_available([]);

    let mut registry = Registry::new();
    register_actors(&mut registry);
    let actors = common::Actors::start(registry, "forge").await;

    // A second pool on the same engine, standing in for dedicated machines.
    let dedicated_pool = format!("dedicated-{nanos}");
    let shutdown = CancellationToken::new();
    let mut dedicated = Registry::new();
    register_actors(&mut dedicated);
    let dedicated_config = ServeConfig {
        endpoint: ENGINE.to_owned(),
        token: Some("default".to_owned()),
        namespace: "default".to_owned(),
        pool_name: dedicated_pool.clone(),
        engine_spawn: EngineSpawnMode::Never,
        ..ServeConfig::default()
    };
    tokio::spawn(dedicated.serve_with_config(dedicated_config, shutdown.clone()));

    let state = GatewayState {
        client: actors.client().clone(),
        access: identity.access(
            &base,
            tartan_config::deployment::Readers::default(),
            Arc::new(SystemClock),
        ),
        webhook_secret: Arc::from(WEBHOOK_SECRET),
        files: tartan::extension_files::ExtensionFiles::new(store.clone()),
        registry: RegistryStore::new(store),
        tree: Arc::default(),
        web_dir: None,
        imports: Default::default(),
        ci_self_issuer: None,
        ci_job_signer: None,
        refused_crawlers: std::sync::Arc::default(),
    };
    common::serve(listener, router(state));
    let minted = common::admin_token(actors.client(), &identity.owner, common::all_scopes()).await;
    TOKEN.set(minted).expect("minted once");
    let forge = Forge {
        base,
        http: reqwest::Client::new(),
    };

    the_api_requires_a_credential(&forge).await;
    let location = orgs_and_repositories_emit_events(&forge, &git_host).await;
    the_tree_nests(&forge, &git_host).await;
    tree_durations_only_describe_authorized_requests(&forge).await;
    deleting_frees_the_path(&forge, &git_host).await;
    ref_events_are_recorded_once_and_filtered_by_pattern(&forge, &location).await;
    placement_puts_actors_in_their_pool(&forge, &dedicated_pool).await;

    shutdown.cancel();
    actors.shutdown().await;
}

/// Overview and Issues use different actors. Their browser timings distinguish those reads
/// without disclosing a repository or a caller to someone refused by authentication.
async fn tree_durations_only_describe_authorized_requests(forge: &Forge) {
    let node = format!("{}/-/api/tree/notes", forge.base);
    let anonymous = forge
        .http
        .get(&node)
        .send()
        .await
        .expect("the gateway answers");
    assert_eq!(anonymous.status(), 200);
    assert!(anonymous.headers().contains_key("server-timing"));

    for (request, code, stages) in [
        (
            forge.http.get(&node),
            200,
            &["auth", "path", "repo_status", "tree"][..],
        ),
        (
            forge.http.get(format!("{node}/-/contributions")),
            200,
            &["auth", "path", "contributions", "tree"][..],
        ),
        (
            forge
                .http
                .post(format!("{node}/-/extensions/tartan.fixture/render/page")),
            404,
            &["auth", "path", "extension_render", "tree"][..],
        ),
    ] {
        let response = request
            .bearer_auth(TOKEN.get().expect("the owner token was minted"))
            .send()
            .await
            .expect("the gateway answers");
        assert_eq!(response.status().as_u16(), code);
        let fields: Vec<_> = response
            .headers()
            .get_all("server-timing")
            .iter()
            .flat_map(|value| value.to_str().expect("timing header").split(", "))
            .map(|entry| entry.split_once(";dur=").expect("name and duration"))
            .collect();
        assert_eq!(fields.len(), stages.len(), "{fields:?}");
        for stage in stages {
            let (_, value) = fields.iter().find(|(name, _)| name == stage).expect(stage);
            let elapsed: f64 = value.parse().expect("milliseconds");
            assert!(elapsed.is_finite() && elapsed >= 0.0, "{stage}: {elapsed}");
        }
    }
}

/// Spec forge-tree, *Deleting*: a repository goes with its Git host storage, a group only once
/// it is empty, and the path can be created again as a new node.
async fn deleting_frees_the_path(forge: &Forge, git_host: &FakeGitHost) {
    let (status, body) = forge
        .post("/-/api/tree", json!({"kind": "group", "slug": "attic"}))
        .await;
    assert_eq!(status, 201, "{body}");
    let (status, old) = forge
        .post("/-/api/tree/attic", json!({"kind": "repo", "slug": "old"}))
        .await;
    assert_eq!(status, 201, "{old}");
    let location = old["git_location"].as_str().expect("location").to_owned();

    let (status, body) = forge.delete("/-/api/tree/attic").await;
    assert_eq!(status, 409, "a group with a repository stays: {body}");
    let (status, body) = forge.delete("/-/api/tree").await;
    assert_eq!(status, 400, "the top level stays: {body}");

    let (status, body) = forge.delete("/-/api/tree/attic/old").await;
    assert_eq!(status, 204, "{body}");
    assert!(
        git_host
            .deleted
            .lock()
            .expect("the lock is never poisoned")
            .contains(&location),
        "the Git host drops the repository"
    );
    let (status, _) = forge.get("/-/api/tree/attic/old").await;
    assert_eq!(status, 404);
    let (status, _) = forge.get("/-/api/tree/attic/old/-/extensions").await;
    assert_eq!(status, 404);
    let (status, attic) = forge.get("/-/api/tree/attic").await;
    assert_eq!((status, attic["children"].clone()), (200, json!([])));
    let (status, _) = forge.delete("/-/api/tree/attic/old").await;
    assert_eq!(status, 404, "deleting twice finds nothing");

    // The path is free: a repository made there is a new one, at a new Git host location.
    let (status, again) = forge
        .post("/-/api/tree/attic", json!({"kind": "repo", "slug": "old"}))
        .await;
    assert_eq!(status, 201, "{again}");
    assert_ne!(again["id"], old["id"]);
    assert_ne!(again["git_location"], old["git_location"]);
    let (status, _) = forge.get("/-/api/tree/attic/old/-/extensions").await;
    assert_eq!(status, 200, "the new repository answers");

    let (status, body) = forge.delete("/-/api/tree/attic/old").await;
    assert_eq!(status, 204, "{body}");
    let (status, body) = forge.delete("/-/api/tree/attic").await;
    assert_eq!(status, 204, "an empty group goes: {body}");
    let (status, _) = forge.get("/-/api/tree/attic").await;
    assert_eq!(status, 404);
    let (status, top) = forge.get("/-/api/tree").await;
    assert_eq!(status, 200);
    assert!(
        !top.to_string().contains("\"attic\""),
        "the top level no longer lists it: {top}"
    );
}

/// The scenarios of spec forge-tree: nested groups, a top-level repository, names shared across
/// kinds, a repository holding nothing, paths too long, and listings.
async fn the_tree_nests(forge: &Forge, git_host: &FakeGitHost) {
    let created = |status: u16, body: &serde_json::Value| assert_eq!(status, 201, "{body}");
    let (status, platform) = forge
        .post(
            "/-/api/tree/acme",
            json!({"kind": "group", "slug": "platform"}),
        )
        .await;
    created(status, &platform);
    assert_eq!(platform["path"], "acme/platform");
    let (status, api) = forge
        .post(
            "/-/api/tree/acme/platform",
            json!({"kind": "repo", "slug": "api"}),
        )
        .await;
    created(status, &api);
    assert_eq!(
        api["clone_url"],
        format!("{}/acme/platform/api.git", forge.base),
        "a nested repository is cloned at its path"
    );
    let location = api["git_location"].as_str().expect("location").to_owned();
    assert!(
        git_host
            .created
            .lock()
            .expect("never poisoned")
            .contains(&location),
        "the Git host has the repository before the forge reports it"
    );
    let (status, notes) = forge
        .post("/-/api/tree", json!({"kind": "repo", "slug": "notes"}))
        .await;
    created(status, &notes);
    assert_eq!(notes["clone_url"], format!("{}/notes.git", forge.base));

    let (status, node) = forge.get("/-/api/tree/acme/platform/api").await;
    assert_eq!((status, node["kind"].clone()), (200, json!("repo")));
    let (status, node) = forge.get("/-/api/tree/notes").await;
    assert_eq!((status, node["kind"].clone()), (200, json!("repo")));
    let (status, node) = forge.get("/-/api/tree/acme/platform").await;
    assert_eq!((status, node["kind"].clone()), (200, json!("group")));
    assert_eq!(
        node["children"],
        json!([{"kind": "repo", "slug": "api", "path": "acme/platform/api", "clone_url": api["clone_url"], "open_issues": 0}])
    );

    // A group and a repository with one name.
    let (status, body) = forge
        .post("/-/api/tree", json!({"kind": "repo", "slug": "acme"}))
        .await;
    assert_eq!(status, 409, "{body}");
    // A repository holds nothing.
    let (status, body) = forge
        .post(
            "/-/api/tree/acme/platform/api",
            json!({"kind": "group", "slug": "more"}),
        )
        .await;
    assert_eq!(status, 400, "{body}");
    // Below a repository, outside `/-/`, and in an unknown group.
    let (status, _) = forge.get("/-/api/tree/acme/platform/api/more").await;
    assert_eq!(status, 404);
    let (status, _) = forge
        .post(
            "/-/api/tree/acme/nope",
            json!({"kind": "repo", "slug": "x"}),
        )
        .await;
    assert_eq!(status, 404);
    let (status, _) = forge.get("/-/api/tree/acme/platform/-/extensions").await;
    assert_eq!(status, 404, "a group has no repository resources");
    let (status, _) = forge.get("/-/api/tree/acme%2Fplatform").await;
    assert_eq!(status, 404, "an encoded slash is not a separator");

    // A path too long: 15 groups of 64 bytes below `acme` make a 979-byte path, and a 45-byte
    // slug in it would make 1025.
    let mut parent = String::from("acme");
    for depth in 0..14 {
        let slug = format!("{depth:02}{}", "d".repeat(62));
        let (status, body) = forge
            .post(
                &format!("/-/api/tree/{parent}"),
                json!({"kind": "group", "slug": slug}),
            )
            .await;
        created(status, &body);
        parent = format!("{parent}/{slug}");
    }
    let (status, body) = forge
        .post(
            &format!("/-/api/tree/{parent}"),
            json!({"kind": "group", "slug": "x".repeat(64)}),
        )
        .await;
    created(status, &body);
    parent = format!("{parent}/{}", "x".repeat(64));
    let len = 1024 - parent.len();
    assert_eq!(len, 45);
    let (status, body) = forge
        .post(
            &format!("/-/api/tree/{parent}"),
            json!({"kind": "repo", "slug": "y".repeat(len)}),
        )
        .await;
    assert_eq!(status, 400, "{body}");

    // `?flat=1` lists every path.
    let (status, flat) = forge.get("/-/api/tree?flat=1").await;
    assert_eq!(status, 200);
    let paths: Vec<&str> = flat["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .filter_map(|node| node["path"].as_str())
        .collect();
    for wanted in [
        "acme",
        "acme/api",
        "acme/platform",
        "acme/platform/api",
        "notes",
    ] {
        assert!(paths.contains(&wanted), "{wanted} in {paths:?}");
    }
}

async fn the_api_requires_a_credential(forge: &Forge) {
    let status = forge
        .http
        .post(format!("{}/-/api/tree", forge.base))
        .json(&json!({"kind": "group", "slug": "acme"}))
        .send()
        .await
        .expect("answers")
        .status()
        .as_u16();
    assert_eq!(status, 401);
    let (status, _) = forge
        .post("/-/api/tree", json!({"kind": "group", "slug": "Not Valid"}))
        .await;
    assert_eq!(status, 400);
}

/// Returns the repository's Git host location.
async fn orgs_and_repositories_emit_events(forge: &Forge, git_host: &FakeGitHost) -> String {
    let (status, _) = forge
        .put("/-/api/subscribers/audit", json!({"pattern": ">"}))
        .await;
    assert_eq!(status, 204);
    let (status, _) = forge
        .put("/-/api/subscribers/refs", json!({"pattern": "ref.*"}))
        .await;
    assert_eq!(status, 204);

    let (status, org) = forge
        .post("/-/api/tree", json!({"kind": "group", "slug": "acme"}))
        .await;
    assert_eq!(status, 201, "{org}");
    assert_eq!(org["kind"], "group");
    let (status, again) = forge
        .post("/-/api/tree", json!({"kind": "group", "slug": "acme"}))
        .await;
    assert_eq!(status, 201);
    assert_eq!(org["id"], again["id"], "creating a group is idempotent");

    let (status, repo) = forge
        .post("/-/api/tree/acme", json!({"kind": "repo", "slug": "api"}))
        .await;
    assert_eq!(status, 201, "{repo}");
    assert_eq!(repo["clone_url"], format!("{}/acme/api.git", forge.base));
    assert_eq!(repo["path"], "acme/api");
    let location = repo["git_location"].as_str().expect("location").to_owned();
    assert_eq!(
        location,
        format!("tartan/{}", repo["id"].as_str().expect("id")),
        "new repositories live at tartan/<id> on the Git host"
    );
    assert!(
        git_host
            .created
            .lock()
            .expect("never poisoned")
            .contains(&location)
    );

    let (status, _) = forge.get("/-/api/tree/acme/nope").await;
    assert_eq!(status, 404);

    let (status, top) = forge.get("/-/api/tree").await;
    assert_eq!(status, 200);
    assert_eq!(
        top,
        json!({"children": [{"kind": "group", "slug": "acme", "path": "acme", "open_issues": 0}], "open_issues": 0})
    );
    let (status, acme) = forge.get("/-/api/tree/acme").await;
    assert_eq!(status, 200);
    assert_eq!(acme["kind"], "group");
    assert_eq!(
        acme["children"],
        json!([{"kind": "repo", "slug": "api", "path": "acme/api", "clone_url": format!("{}/acme/api.git", forge.base), "open_issues": 0}])
    );
    let (status, _) = forge.get("/-/api/tree/nope").await;
    assert_eq!(status, 404);

    let wanted = ["group.created", "group.ready", "repo.created", "repo.ready"];
    let events = forge
        .received_until("audit", |events| {
            let seen = types(events);
            wanted.iter().all(|kind| seen.iter().any(|t| t == kind))
        })
        .await;
    let group_source = format!("group:{}", org["id"].as_str().expect("id"));
    let repo_source = format!("repo:{}", repo["id"].as_str().expect("id"));
    let created = events
        .iter()
        .find(|e| e["type"] == "group.created")
        .expect("group.created");
    // A top-level group is created in the root group's log.
    let root_source = created["source"].as_str().expect("source").to_owned();
    assert!(root_source.starts_with("group:"), "{root_source}");
    assert_ne!(root_source, group_source);
    for (kind, source) in [
        ("group.created", root_source.as_str()),
        ("group.ready", group_source.as_str()),
        ("repo.created", group_source.as_str()),
        ("repo.ready", repo_source.as_str()),
    ] {
        let matching: Vec<_> = events.iter().filter(|e| e["type"] == kind).collect();
        assert_eq!(matching.len(), 1, "exactly one {kind}: {events:#?}");
        assert_eq!(matching[0]["source"], source, "{kind}");
    }
    let repo_created = events
        .iter()
        .find(|e| e["type"] == "repo.created")
        .expect("repo.created");
    assert_eq!(repo_created["data"]["path"], "acme/api");
    assert_eq!(repo_created["data"]["parent_id"], org["id"]);
    location
}

async fn ref_events_are_recorded_once_and_filtered_by_pattern(forge: &Forge, location: &str) {
    let zero = "0".repeat(40);
    let (a, b) = ("a".repeat(40), "b".repeat(40));
    let batch = json!([
        ref_event(location, "1", "refs/heads/main", &zero, &a),
        ref_event(location, "1", "refs/heads/dev", &zero, &a),
        ref_event(location, "2", "refs/heads/main", &a, &b),
        // The repository's path is not a location the Git host uses.
        ref_event("acme/api", "7", "refs/heads/main", &zero, &a),
        ref_event("elsewhere/unknown", "7", "refs/heads/main", &zero, &a),
    ]);
    let body = serde_json::to_vec(&batch).expect("encode");

    assert_eq!(forge.post_hook(&body, "sha256=00").await, 401);
    assert_eq!(forge.post_hook(&body, &sign(&body)).await, 204);
    // The host delivers at least once; a repeat must not duplicate anything.
    assert_eq!(forge.post_hook(&body, &sign(&body)).await, 204);

    let refs = forge
        .received_until("refs", |events| events.len() >= 3)
        .await;
    assert_eq!(types(&refs), vec!["ref.updated"; 3], "{refs:#?}");
    let updates: Vec<(String, String)> = refs
        .iter()
        .map(|e| {
            (
                e["data"]["ref_name"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned(),
                e["data"]["new"].as_str().unwrap_or_default().to_owned(),
            )
        })
        .collect();
    assert_eq!(
        updates,
        vec![
            ("refs/heads/main".to_owned(), a.clone()),
            ("refs/heads/dev".to_owned(), a.clone()),
            ("refs/heads/main".to_owned(), b.clone()),
        ]
    );

    let audit = forge
        .received_until("audit", |events| {
            types(events)
                .iter()
                .filter(|t| *t == "push.accepted")
                .count()
                >= 2
                && types(events).iter().filter(|t| *t == "ref.updated").count() >= 3
        })
        .await;
    // Give a duplicate delivery time to show up before counting.
    tokio::time::sleep(Duration::from_secs(2)).await;
    let audit = forge
        .received_until("audit", |e| e.len() >= audit.len())
        .await;
    let pushes = types(&audit)
        .iter()
        .filter(|t| *t == "push.accepted")
        .count();
    let updates = types(&audit).iter().filter(|t| *t == "ref.updated").count();
    assert_eq!((pushes, updates), (2, 3), "{audit:#?}");

    let mut seen = BTreeSet::new();
    let mut last_seq_by_source = std::collections::BTreeMap::new();
    for event in &audit {
        let source = event["source"].as_str().expect("source").to_owned();
        let seq = event["seq"].as_u64().expect("seq");
        assert!(
            seen.insert((source.clone(), seq)),
            "duplicate {source}:{seq}"
        );
        let last = last_seq_by_source.insert(source.clone(), seq).unwrap_or(0);
        assert!(seq > last, "{source} out of order: {seq} after {last}");
    }
}

async fn placement_puts_actors_in_their_pool(forge: &Forge, dedicated_pool: &str) {
    let (status, body) = forge
        .put(
            "/-/api/placements",
            json!({"target": "group/big", "pool": dedicated_pool}),
        )
        .await;
    assert_eq!(status, 204, "{body}");
    let (status, body) = forge
        .put(
            "/-/api/placements",
            json!({"target": "nonsense", "pool": "x"}),
        )
        .await;
    assert_eq!(status, 400, "{body}");

    let (status, org) = forge
        .post("/-/api/tree", json!({"kind": "group", "slug": "big"}))
        .await;
    assert_eq!(status, 201, "{org}");
    assert_eq!(org["pool"], dedicated_pool);
    let (status, org_status) = forge.get("/-/api/tree/big").await;
    assert_eq!(status, 200, "{org_status}");
    assert_eq!(
        org_status["pool"], dedicated_pool,
        "the org actor runs in its pool"
    );

    let (status, repo) = forge
        .post(
            "/-/api/tree/big",
            json!({"kind": "repo", "slug": "monorepo"}),
        )
        .await;
    assert_eq!(status, 201, "{repo}");
    let (status, view) = forge.get("/-/api/tree/big/monorepo").await;
    assert_eq!(status, 200, "{view}");
    assert_eq!(
        view["hosted_in"], dedicated_pool,
        "its repositories follow the org"
    );

    let (status, acme) = forge.get("/-/api/tree/acme").await;
    assert_eq!(status, 200);
    assert_ne!(
        acme["pool"], dedicated_pool,
        "other orgs stay in the default pool"
    );
}
