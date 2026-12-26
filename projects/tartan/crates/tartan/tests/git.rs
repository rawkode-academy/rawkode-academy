//! Git through the whole stack: RustFS, walgit, the Rivet engine and the gateway, driven by the
//! `git` CLI.
//!
//! Needs `WALGIT_BIN`, `RIVET_ENGINE_BINARY_PATH`, the first-party modules
//! (`TARTAN_EXTENSION_MODULES`, `TARTAN_MODULE_SOURCE`, `CUE_REGISTRY`), `TARTAN_PULLS_PACKAGE`,
//! `TARTAN_REVIEWS_PACKAGE`, `TARTAN_RELEASES_PACKAGE`, `TARTAN_MIRRORS_PACKAGE`,
//! `TARTAN_CUENV_BUILD_PACKAGE`, and `rustfs`, `rclone` and `git` on `PATH`; `scripts/e2e.sh` provides them.

#[path = "git/approvals.rs"]
mod approvals;
mod common;
#[path = "git/contributors.rs"]
mod contributors;
#[path = "git/imports.rs"]
mod imports;
#[path = "git/mirrors.rs"]
mod mirrors;
#[path = "git/pulls.rs"]
mod pulls;
#[path = "git/releases.rs"]
mod releases;
#[path = "git/sign_in.rs"]
mod sign_in;
#[path = "git/unaffected.rs"]
mod unaffected;

use std::net::TcpListener as StdListener;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};

use rivetkit::Registry;
use serde_json::{Value, json};
use tartan::{GatewayState, RegistryStore, router};
use tartan_forge::{
    Extensions, GitObjectReader, GitTreeReader, Services, WalgitClient, install_services,
    register_actors,
};
use tartan_identity_api::TokenScope;
use tokio::process::{Child, Command};

const WEBHOOK_SECRET: &str = "git-test-webhook-secret";
const GIT_HOST_TOKEN: &str = "git-test-host-token";
const S3_ACCESS_KEY: &str = "tartantest";
const S3_SECRET_KEY: &str = "tartantestsecret";
const BUCKET: &str = "tartan-test";
const WEB_PAGE: &str = "<title>the web interface</title>";
const DEADLINE: Duration = Duration::from_secs(60);
/// The owner's access token, minted once the identity actor runs.
static TOKEN: std::sync::OnceLock<String> = std::sync::OnceLock::new();

fn token() -> &'static str {
    TOKEN.get().expect("the token is minted before any request")
}

/// The configuration the test pushes: Issues, through its module, with typed properties.
const ISSUES_CONFIG: &str = r#"package tartan

import (
	"tartan.rawkode.academy/types"
	"tartan.rawkode.academy/issues"
)

private: true

extensions: "issues.tartan.rawkode.academy": issues.#Extension & {settings: {
	closeFromCommits: {repository: true, projects: ["web"]}
	properties: {
		status:   types.#Select & {options: ["todo", "done"], default: "todo"}
		estimate: types.#Number & {min: 0}
	}
}}
projects: extensions: "issues.tartan.rawkode.academy": issues.#Extension
"#;

fn free_port() -> u16 {
    StdListener::bind("127.0.0.1:0")
        .and_then(|listener| listener.local_addr())
        .expect("a free port")
        .port()
}

async fn wait_for_port(port: u16, what: &str, log: &Path) {
    let start = Instant::now();
    while tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .is_err()
    {
        assert!(
            start.elapsed() < DEADLINE,
            "{what} did not start on {port}:\n{}",
            std::fs::read_to_string(log).unwrap_or_default()
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// A child process that is killed when the test ends.
fn spawn(command: &mut Command, log: &Path) -> Child {
    let file = std::fs::File::create(log).expect("log file");
    command
        .stdout(Stdio::from(file.try_clone().expect("clone log handle")))
        .stderr(Stdio::from(file))
        .kill_on_drop(true)
        .spawn()
        .unwrap_or_else(|error| panic!("spawn {command:?}: {error}"))
}

async fn run(dir: &Path, program: &str, args: &[&str]) -> String {
    let output = Command::new(program)
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_AUTHOR_NAME", "Alice")
        .env("GIT_AUTHOR_EMAIL", "alice@example.com")
        .env("GIT_COMMITTER_NAME", "Alice")
        .env("GIT_COMMITTER_EMAIL", "alice@example.com")
        .output()
        .await
        .unwrap_or_else(|error| panic!("run {program}: {error}"));
    assert!(
        output.status.success(),
        "{program} {args:?} failed: {}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

fn work_dir(dir: &Path) -> PathBuf {
    dir.join("work")
}

/// A stand-in for the built web interface: without `.git`, its pages share Git's addresses.
fn web_dir(dir: &Path) -> PathBuf {
    let web = dir.join("web");
    std::fs::create_dir(&web).expect("the web's directory");
    std::fs::write(web.join("index.html"), WEB_PAGE).expect("the web's page");
    web
}

fn walgit_config(dir: &Path, port: u16, s3_port: u16, gateway_port: u16, roles: &str) -> PathBuf {
    let path = dir.join(format!("walgit-{port}.toml"));
    let cache = dir.join(format!("walgit-cache-{port}"));
    let config = format!(
        r#"
[server]
listen = "127.0.0.1:{port}"
public_url = "http://127.0.0.1:{port}"
auto_create_on_push = false
roles = {roles}

[server.tls]
mode = "off"

[server.auth]
mode = "token"
anonymous_read = true
tokens = [{{ principal = "tartan", token = "{GIT_HOST_TOKEN}", write = true, admin = true }}]
trusted_forwarders = ["tartan"]

[store]
backend = "s3"
bucket = "{BUCKET}"
prefix = "git"

[store.s3]
endpoint = "http://127.0.0.1:{s3_port}"
region = "us-east-1"
access_key_env = "TARTAN_S3_ACCESS_KEY"
secret_key_env = "TARTAN_S3_SECRET_KEY"
force_path_style = true

[cache]
dir = "{cache}"
max_bytes = "1GiB"

[wal]
# Exercise checkpoints during this suite's ordered ref updates and cold clone.
snapshot_every_entries = 2
checkpoint_interval = "0s"

[events]
webhook_url = "http://127.0.0.1:{gateway_port}/-/hooks/git-host"
webhook_secret = "{WEBHOOK_SECRET}"
sweep_interval = "1s"
"#,
        cache = cache.display(),
    );
    std::fs::write(&path, config).expect("write walgit config");
    path
}

fn walgit(config: &Path, log: &Path) -> Child {
    let binary = std::env::var("WALGIT_BIN").expect("WALGIT_BIN names a walgit binary");
    spawn(
        Command::new(binary)
            .arg("--config")
            .arg(config)
            .env("TARTAN_S3_ACCESS_KEY", S3_ACCESS_KEY)
            .env("TARTAN_S3_SECRET_KEY", S3_SECRET_KEY),
        log,
    )
}

async fn api(http: &reqwest::Client, base: &str, path: &str, body: Value) -> Value {
    let response = http
        .post(format!("{base}{path}"))
        .bearer_auth(token())
        .json(&body)
        .send()
        .await
        .expect("gateway answers");
    let status = response.status();
    let body: Value = response.json().await.expect("json");
    assert!(status.is_success(), "{path}: {status} {body}");
    body
}

/// Git storage and the gateway must agree on the shapes the hosted MCP server reads: context,
/// event cursor, project index, tool catalogue and tree-only impact result.
async fn agent_reads_private_repository(base: &str, sha: &str) {
    let http = reqwest::Client::new();
    let get = async |resource: &str| -> Value {
        let path = format!("/-/api/tree/acme/platform/api/-/{resource}");
        let response = tokio::time::timeout(
            DEADLINE,
            http.get(format!("{base}{path}"))
                .bearer_auth(token())
                .send(),
        )
        .await
        .expect("gateway answers in time")
        .expect("gateway answers");
        let status = response.status();
        let body: Value = response.json().await.expect("json");
        assert!(status.is_success(), "{path}: {status} {body}");
        body
    };
    let refs = get("code/refs").await;
    let status = get("config/status").await;
    let head = refs["head"]["sha"].as_str().expect("HEAD sha");
    assert_eq!(status["applied"]["commit"], head, "{status}");
    assert_eq!(status["projects"]["commit"], head, "{status}");
    assert_eq!(status["projects"]["state"], "ready", "{status}");
    assert!(get("extensions").await.is_array());
    let tools = get("tools").await;
    assert!(
        tools
            .as_array()
            .is_some_and(|tools| tools.iter().any(|tool| {
                tool["extension"] == "issues.tartan.rawkode.academy"
                    && tool["name"] == "list"
                    && tool["access"] == "read"
                    && tool["pin"].is_string()
                    && tool["input"]["type"] == "object"
            })),
        "{tools}"
    );
    let projects = get("projects").await;
    assert_eq!(projects[0]["name"], "web", "{projects}");
    let impact = get(&format!("commits/{sha}/impact")).await;
    assert_eq!(impact["projectMapCommit"], sha);
    assert_eq!(
        impact["projects"][0]["files"]["paths"],
        json!(["web/env.cue", "web/tartan.cue"])
    );
    assert_eq!(
        impact["unassigned"]["paths"],
        json!(["cue.mod/module.cue", "tartan.cue"])
    );
    let events = get("events?latest=true&n=3").await;
    assert!(
        events["source"]
            .as_str()
            .is_some_and(|s| s.starts_with("repo:"))
    );
    assert_eq!(events["events"].as_array().map(Vec::len), Some(3));
    assert!(events["after"].is_u64());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs WALGIT_BIN, rustfs, rclone and a Rivet engine; run scripts/e2e.sh"]
async fn git_round_trips_through_walgit_and_emits_ref_events() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter("warn")
        .with_test_writer()
        .try_init();
    let temp = tempfile::tempdir().expect("temp dir");
    let dir = temp.path();
    let logs = dir.join("logs");
    std::fs::create_dir_all(&logs).expect("logs dir");

    // Object storage.
    let s3_port = free_port();
    std::fs::create_dir_all(dir.join("rustfs")).expect("rustfs dir");
    let _rustfs = spawn(
        Command::new("rustfs")
            .args(["server", "--address", &format!("127.0.0.1:{s3_port}")])
            .arg(dir.join("rustfs"))
            .env("RUSTFS_CONSOLE_ENABLE", "false")
            .env("RUSTFS_CONSOLE_ADDRESS", "127.0.0.1:0")
            .env("RUSTFS_ACCESS_KEY", S3_ACCESS_KEY)
            .env("RUSTFS_SECRET_KEY", S3_SECRET_KEY),
        &logs.join("rustfs.log"),
    );
    wait_for_port(s3_port, "rustfs", &logs.join("rustfs.log")).await;
    let made = Command::new("rclone")
        .args(["mkdir", &format!("test:{BUCKET}")])
        .env("RCLONE_CONFIG_TEST_TYPE", "s3")
        .env("RCLONE_CONFIG_TEST_PROVIDER", "Other")
        .env(
            "RCLONE_CONFIG_TEST_ENDPOINT",
            format!("http://127.0.0.1:{s3_port}"),
        )
        .env("RCLONE_CONFIG_TEST_ACCESS_KEY_ID", S3_ACCESS_KEY)
        .env("RCLONE_CONFIG_TEST_SECRET_ACCESS_KEY", S3_SECRET_KEY)
        .status()
        .await
        .expect("rclone runs");
    assert!(made.success(), "create the bucket");

    // The gateway's listener first, so walgit can be told where to post events.
    let listener = common::gateway_listener().await;
    let gateway_port = listener.local_addr().expect("address").port();
    let base = format!("http://127.0.0.1:{gateway_port}");

    // walgit: one host with every role, including the events bridge.
    let walgit_port = free_port();
    let config = walgit_config(dir, walgit_port, s3_port, gateway_port, "[]");
    let _walgit = walgit(&config, &logs.join("walgit.log"));
    wait_for_port(walgit_port, "walgit", &logs.join("walgit.log")).await;

    // The actors and the gateway.
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("after 1970")
        .as_nanos();
    let store: Arc<dyn object_store::ObjectStore> = Arc::new(object_store::memory::InMemory::new());
    let registry = RegistryStore::new(store.clone());
    let extensions = Arc::new(Extensions::new(
        tartan_extensions::ExtensionRuntime::new().expect("runtime"),
        store.clone(),
    ));
    let runner = Arc::new(tartan_forge::ci::FakeRunnerBackend::new());
    let identity = common::IdentityWorld::start().await;
    let clock = Arc::new(common::TestClock::default());
    let secrets: Arc<dyn tartan::secrets::SecretStore> = Arc::new(
        tartan::secrets::ObjectSecrets::new(
            Arc::new(object_store::memory::InMemory::new()),
            Some(mirrors::SECRETS_KEY),
        )
        .expect("secrets key"),
    );
    let fake_ssh = mirrors::fake_ssh(dir).display().to_string();
    let updater = tartan::branch_updates::GitBranchUpdater::new(&dir.join("state"));
    #[cfg(feature = "dev-identity")]
    let updater = updater.with_private_remotes();
    install_services(Services {
        inventory_repository: None,
        public_url: base.clone(),
        extensions: extensions.clone(),
        forge_id: format!("git-test-{nanos}"),
        git_host: Arc::new(
            WalgitClient::new(
                &format!("http://127.0.0.1:{walgit_port}"),
                Some(GIT_HOST_TOKEN.to_owned()),
            )
            .with_cache(tartan_forge::GitCache::new(
                dir.join("state/git"),
                tartan_forge::GIT_CACHE_MAX_BYTES,
            )),
        ),
        clock: clock.clone(),
        owners: identity.owners(),
        readers: tartan_config::deployment::Readers::default(),
        participants: Default::default(),
        resolver: identity.resolver.clone(),
        identity_limits: tartan_forge::IdentityLimits::default(),
        objects: store.clone(),
        state_dir: dir.join("state"),
        branch_updater: Arc::new(updater),
        // Mirrors push over a stand-in for ssh to repositories on this machine.
        remotes: Arc::new(
            tartan::remotes::GitRemotes::new(
                secrets,
                vec![mirrors::KNOWN_HOST.to_owned()],
                &dir.join("state"),
            )
            .with_ssh(fake_ssh),
        ),
        ci_runner: runner.clone(),
        ci_config: Some(tartan_config::deployment::CiDeploymentConfig {
            max_concurrent: 2,
            default_deadline_secs: 300,
            allowed_repos: vec!["*".to_owned()],
            runner_image: Some(format!("ghcr.io/acme/runner@sha256:{}", "0".repeat(64))),
            cuenv_pin: Some("v0.94.0".to_owned()),
            backend: tartan_config::deployment::CiBackendConfig::Disabled,
        }),
    })
    .expect("installed once");
    // The deployment lists no modules until a test syncs some.
    extensions.set_available([]);
    let mut actor_registry = Registry::new();
    register_actors(&mut actor_registry);
    let actors = common::Actors::start(actor_registry, "git").await;
    let client = actors.client().clone();
    let state = GatewayState {
        client: client.clone(),
        access: identity.access_client(
            &base,
            tartan_config::deployment::Readers::Owners,
            tartan_config::deployment::Readers::SignedIn,
            clock,
            Vec::new(),
            tartan::settings::WebClient::Confidential(identity.keyset.clone()),
        ),
        webhook_secret: Arc::from(WEBHOOK_SECRET.as_bytes()),
        files: tartan::extension_files::ExtensionFiles::new(store.clone()),
        registry: registry.clone(),
        tree: Arc::default(),
        web_dir: Some(web_dir(dir).into()),
        imports: Arc::new(tartan::import::Imports::with_github_api(base.clone())),
        ci_self_issuer: None,
        ci_job_signer: None,
        refused_crawlers: std::sync::Arc::default(),
    };
    common::serve(listener, imports::github(router(state), &base));
    let minted = common::admin_token(&client, &identity.owner, common::all_scopes()).await;
    TOKEN.set(minted).expect("minted once");

    let http = reqwest::Client::new();
    let subscribed = http
        .put(format!("{base}/-/api/subscribers/refs"))
        .bearer_auth(token())
        .json(&json!({"pattern": "ref.>"}))
        .send()
        .await
        .expect("answers");
    assert_eq!(subscribed.status().as_u16(), 204);
    // A nested repository: clone URLs and Git reads go by its path at any depth.
    api(
        &http,
        &base,
        "/-/api/tree",
        json!({"kind": "group", "slug": "acme"}),
    )
    .await;
    api(
        &http,
        &base,
        "/-/api/tree/acme",
        json!({"kind": "group", "slug": "platform"}),
    )
    .await;
    let repo = api(
        &http,
        &base,
        "/-/api/tree/acme/platform",
        json!({"kind": "repo", "slug": "api"}),
    )
    .await;
    let clone_url = repo["clone_url"].as_str().expect("clone url").to_owned();
    assert_eq!(clone_url, format!("{base}/acme/platform/api.git"));
    let bare_url = format!("{base}/acme/platform/api");
    // People push with their Tartan token; the gateway forwards with the forge's Git host
    // token and names them, so the Git host records who pushed.
    let auth = format!("http.extraHeader=Authorization: Bearer {}", token());
    let me: Value = http
        .get(format!("{base}/-/api/me"))
        .bearer_auth(token())
        .send()
        .await
        .expect("answers")
        .json()
        .await
        .expect("json");
    let account = me["account"].as_str().expect("an account").to_owned();
    // A credential that looks like a Tartan token but is not one is challenged, so Git asks.
    let refused = http
        .get(format!("{clone_url}/info/refs?service=git-receive-pack"))
        .basic_auth("git", Some("tartan_pat_not-a-real-token"))
        .send()
        .await
        .expect("answers");
    assert_eq!(refused.status().as_u16(), 401);
    assert!(
        refused
            .headers()
            .get("www-authenticate")
            .is_some_and(|v| v.to_str().unwrap_or_default().starts_with("Basic")),
        "Git is asked for credentials"
    );
    // Unauthenticated pushes and arbitrary Authorization headers are rejected at the gateway
    // even on a public repository.
    let anon_push = http
        .get(format!("{clone_url}/info/refs?service=git-receive-pack"))
        .send()
        .await
        .expect("answers");
    assert_eq!(anon_push.status().as_u16(), 401);
    let arbitrary_push = http
        .post(format!("{clone_url}/git-receive-pack"))
        .bearer_auth("some-arbitrary-header-not-the-git-host-token")
        .send()
        .await
        .expect("answers");
    assert_eq!(arbitrary_push.status().as_u16(), 401);
    let push = |refspec: &'static str| {
        let auth = auth.clone();
        let url = clone_url.clone();
        let work = work_dir(dir);
        async move {
            run(
                &work,
                "git",
                &["-c", &auth, "push", "--quiet", &url, refspec],
            )
            .await
        }
    };

    // Push: create main, a branch, update main, delete the branch.
    let work = work_dir(dir);
    std::fs::create_dir_all(&work).expect("work dir");
    run(&work, "git", &["init", "--quiet", "--initial-branch=main"]).await;
    std::fs::write(work.join("README.md"), "one\n").expect("write");
    // Two complete 1x1 images, plus genuine JSON in a misleadingly named blob.
    use base64::Engine as _;
    let decode = |s: &str| {
        base64::engine::general_purpose::STANDARD
            .decode(s)
            .expect("image")
    };
    let images = [
        (
            "icon.png",
            "image/png",
            decode(
                "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=",
            ),
        ),
        (
            "logo.webp",
            "image/webp",
            decode("UklGRiIAAABXRUJQVlA4IBYAAAAwAQCdASoBAAEADsD+JaQAA3AAAAAA"),
        ),
        (
            "bad.png",
            "text/plain; charset=utf-8",
            br#"{"binary":true}"#.to_vec(),
        ),
        ("data.bin", "application/octet-stream", vec![0, 1, 255]),
    ];
    for (path, _, data) in &images {
        std::fs::write(work.join(path), data).expect("write image");
    }
    run(
        &work,
        "git",
        &[
            "add",
            "README.md",
            "icon.png",
            "logo.webp",
            "bad.png",
            "data.bin",
        ],
    )
    .await;
    run(&work, "git", &["commit", "--quiet", "-m", "one"]).await;
    let first = run(&work, "git", &["rev-parse", "HEAD"]).await;
    push("main").await;
    push("main:refs/heads/topic").await;
    std::fs::write(work.join("README.md"), "two\n").expect("write");
    run(&work, "git", &["commit", "--quiet", "-am", "two"]).await;
    let second = run(&work, "git", &["rev-parse", "HEAD"]).await;
    push("main").await;
    push(":refs/heads/topic").await;

    // Clone from the host that took the pushes.
    let clone = dir.join("clone");
    run(
        dir,
        "git",
        &[
            "clone",
            "--quiet",
            &clone_url,
            clone.to_str().expect("utf-8"),
        ],
    )
    .await;
    assert_eq!(run(&clone, "git", &["rev-parse", "HEAD"]).await, second);
    let readme = std::fs::read_to_string(clone.join("README.md")).expect("read");
    assert_eq!(readme, "two\n");

    // Browsing the code through the forge: files, history and diffs from the Git host's API.
    let code = |path: String| {
        let http = http.clone();
        let base = base.clone();
        async move {
            let response = http
                .get(format!("{base}/-/api/tree/acme/platform/api/-/code/{path}"))
                .bearer_auth(token())
                .send()
                .await
                .expect("gateway answers");
            let status = response.status().as_u16();
            let text = response.text().await.expect("body");
            (status, text)
        }
    };
    let json = |text: &str| serde_json::from_str::<Value>(text).expect("json");
    let (status, refs) = code("refs".to_owned()).await;
    assert_eq!(status, 200, "{refs}");
    assert_eq!(json(&refs)["head"]["sha"], second.as_str());
    let (status, tree) = code(format!("tree/{second}")).await;
    assert_eq!(status, 200, "{tree}");
    assert_eq!(json(&tree)["entries"][0]["name"], "README.md");
    let (status, blob) = code(format!("blob/{second}/README.md")).await;
    assert_eq!(status, 200, "{blob}");
    assert_eq!(json(&blob)["contents"], "two\n");
    // Existing links and newly generated cache-busting URLs must both serve the file.
    for (path, mime, data) in &images {
        for query in ["raw", "raw&v=2"] {
            let url =
                format!("{base}/-/api/tree/acme/platform/api/-/code/blob/{second}/{path}?{query}");
            let response = http
                .get(url)
                .bearer_auth(token())
                .send()
                .await
                .expect("raw blob");
            assert_eq!(response.status(), 200, "{path}?{query}");
            assert_eq!(response.headers()["content-type"], *mime, "{path}?{query}");
            assert_eq!(
                response.bytes().await.expect("file bytes").as_ref(),
                data.as_slice(),
                "{path}?{query}"
            );
        }
    }
    let (status, metadata) = code(format!("blob/{second}/icon.png")).await;
    assert_eq!(status, 200);
    assert_eq!(json(&metadata)["binary"], true);
    let (status, commit) = code(format!("commit/{second}")).await;
    assert_eq!(status, 200, "{commit}");
    let commit = json(&commit);
    assert!(
        commit["patch"]
            .as_str()
            .unwrap_or_default()
            .contains("+two"),
        "{commit}"
    );
    assert_eq!(
        commit["commit"]["change_id"],
        Value::Null,
        "a plain Git commit"
    );
    // Search finds file paths and matching lines at a commit.
    let (status, found) = code(format!("search/{second}?q=TWO")).await;
    assert_eq!(status, 200, "{found}");
    let found = json(&found);
    assert_eq!(
        found["matches"].as_array().map(Vec::len),
        Some(0),
        "{found}"
    );
    let (status, found) = code(format!("search/{second}?q=two")).await;
    assert_eq!(status, 200, "{found}");
    let found = json(&found);
    assert_eq!(found["files"], 1 + images.len(), "{found}");
    assert_eq!(found["matches"][0]["path"], "README.md", "{found}");
    assert_eq!(found["matches"][0]["line"], 1, "{found}");
    let (status, found) = code(format!("search/{second}?q=readme")).await;
    assert_eq!(status, 200, "{found}");
    assert_eq!(json(&found)["paths"][0], "README.md", "{found}");
    // Only a full commit id is searched.
    assert_eq!(code("search/main?q=two".to_owned()).await.0, 404);
    // The Git host's administration is not reachable through the forge.
    assert_eq!(code("settings".to_owned()).await.0, 404);
    assert_eq!(code("ops/fsck".to_owned()).await.0, 404);

    // A commit Jujutsu wrote records its change id in a `change-id` header.
    let raw = run(&work, "git", &["cat-file", "commit", "HEAD"]).await;
    let (headers, message) = raw.split_once("\n\n").expect("a commit");
    let with_change =
        format!("{headers}\nchange-id zzzzyyyyxxxxwwwwvvvvuuuuttttssss\n\njj: {message}\n");
    std::fs::write(dir.join("jj-commit"), &with_change).expect("write");
    let jj_commit = run(
        &work,
        "git",
        &[
            "hash-object",
            "-t",
            "commit",
            "-w",
            dir.join("jj-commit").to_str().expect("utf-8"),
        ],
    )
    .await;
    run(&work, "git", &["update-ref", "refs/heads/jj", &jj_commit]).await;
    push("refs/heads/jj:refs/heads/jj").await;
    let (status, page) = code("commits?ref=jj&n=2".to_owned()).await;
    assert_eq!(status, 200, "{page}");
    let page = json(&page);
    assert_eq!(page["commits"][0]["sha"], jj_commit.as_str());
    assert_eq!(
        page["commits"][0]["change_id"],
        "zzzzyyyyxxxxwwwwvvvvuuuuttttssss"
    );
    assert_eq!(page["commits"][1]["change_id"], Value::Null);

    // Rewriting the change and pushing again records a second revision of it; the forge
    // learns each from the signature walk of the update that brought it.
    let rewritten = format!(
        "{headers}\nchange-id zzzzyyyyxxxxwwwwvvvvuuuuttttssss\n\njj: rewritten {message}\n"
    );
    std::fs::write(dir.join("jj-commit-2"), &rewritten).expect("write");
    let jj_rewritten = run(
        &work,
        "git",
        &[
            "hash-object",
            "-t",
            "commit",
            "-w",
            dir.join("jj-commit-2").to_str().expect("utf-8"),
        ],
    )
    .await;
    run(
        &work,
        "git",
        &["update-ref", "refs/heads/jj", &jj_rewritten],
    )
    .await;
    push("+refs/heads/jj:refs/heads/jj").await;
    let start = Instant::now();
    let revisions = loop {
        let (status, body) = code("revisions/zzzzyyyyxxxxwwwwvvvvuuuuttttssss".to_owned()).await;
        assert_eq!(status, 200, "{body}");
        let body = json(&body);
        let shas: Vec<String> = body["revisions"]
            .as_array()
            .expect("revisions")
            .iter()
            .map(|r| r["sha"].as_str().expect("sha").to_owned())
            .collect();
        if shas.len() == 2 || start.elapsed() > Duration::from_secs(60) {
            break shas;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    };
    assert_eq!(revisions, vec![jj_commit.clone(), jj_rewritten.clone()]);
    let (status, _) = code("revisions/abc".to_owned()).await;
    assert_eq!(status, 404);

    // A commit Jujutsu wrote with an unresolved conflict names the conflict's trees (side,
    // base, side) in a `jj:trees` header; its Git tree holds them under `.jjconflict-*`.
    let blob = |name: &'static str, text: &'static str| {
        let file = dir.join(name);
        let work = work.clone();
        async move {
            std::fs::write(&file, text).expect("write");
            run(
                &work,
                "git",
                &["hash-object", "-w", file.to_str().expect("utf-8")],
            )
            .await
        }
    };
    let tree_of = |entries: Vec<(String, String)>| {
        let work = work.clone();
        async move {
            run(&work, "git", &["read-tree", "--empty"]).await;
            for (path, oid) in &entries {
                let info = format!("100644,{oid},{path}");
                run(
                    &work,
                    "git",
                    &["update-index", "--add", "--cacheinfo", &info],
                )
                .await;
            }
            run(&work, "git", &["write-tree"]).await
        }
    };
    let base_tree = tree_of(vec![(
        "README.md".to_owned(),
        blob("c-base", "base\n").await,
    )])
    .await;
    let side_one = tree_of(vec![("README.md".to_owned(), blob("c-one", "one\n").await)]).await;
    let side_two = tree_of(vec![("README.md".to_owned(), blob("c-two", "two\n").await)]).await;
    run(&work, "git", &["read-tree", "--empty"]).await;
    for (prefix, tree) in [
        (".jjconflict-side-0/", &side_one),
        (".jjconflict-base-0/", &base_tree),
        (".jjconflict-side-1/", &side_two),
    ] {
        run(
            &work,
            "git",
            &["read-tree", &format!("--prefix={prefix}"), tree],
        )
        .await;
    }
    let visible = run(&work, "git", &["write-tree"]).await;
    run(&work, "git", &["read-tree", "HEAD"]).await;
    let parent = run(&work, "git", &["rev-parse", "HEAD"]).await;
    let conflicted = format!(
        "tree {visible}\nparent {parent}\nauthor Alice <alice@example.com> 1700000000 +0000\n\
         committer Alice <alice@example.com> 1700000000 +0000\n\
         jj:trees {side_one} {base_tree} {side_two}\n\
         change-id yyyyyyyyxxxxwwwwvvvvuuuuttttssss\n\nconflicted\n"
    );
    std::fs::write(dir.join("jj-conflict"), &conflicted).expect("write");
    let jj_conflict = run(
        &work,
        "git",
        &[
            "hash-object",
            "-t",
            "commit",
            "-w",
            "--literally",
            dir.join("jj-conflict").to_str().expect("utf-8"),
        ],
    )
    .await;
    run(&work, "git", &["update-ref", "refs/heads/jj", &jj_conflict]).await;
    push("+refs/heads/jj:refs/heads/jj").await;
    let (status, detail) = code(format!("commit/{jj_conflict}")).await;
    assert_eq!(status, 200, "{detail}");
    assert_eq!(json(&detail)["commit"]["conflicted"], true, "{detail}");
    let (status, plain) = code(format!("commit/{second}")).await;
    assert_eq!(status, 200, "{plain}");
    assert_eq!(json(&plain)["commit"]["conflicted"], false, "{plain}");
    let (status, found) = code(format!("conflicts/{jj_conflict}")).await;
    assert_eq!(status, 200, "{found}");
    let found = json(&found);
    assert_eq!(found["sides"], 2, "{found}");
    assert_eq!(found["paths"][0]["path"], "README.md", "{found}");
    assert_eq!(found["paths"][0]["sides"][0]["text"], "one\n", "{found}");
    assert_eq!(found["paths"][0]["sides"][1]["text"], "two\n", "{found}");
    assert_eq!(found["paths"][0]["bases"][0]["text"], "base\n", "{found}");
    let (status, none) = code(format!("conflicts/{second}")).await;
    assert_eq!(status, 200, "{none}");
    assert_eq!(json(&none)["sides"], 0, "{none}");
    push(":refs/heads/jj").await;

    // A group is not a repository: its `.git` URL answers 404, as does an unknown path.
    for path in ["acme/platform", "acme/nope", "acme/platform/api/more"] {
        let status = http
            .get(format!(
                "{base}/{path}.git/info/refs?service=git-upload-pack"
            ))
            .header("authorization", format!("Bearer {GIT_HOST_TOKEN}"))
            .send()
            .await
            .expect("answers")
            .status();
        assert_eq!(status.as_u16(), 404, "{path}");
    }

    // A large push streams through the gateway: 50 MB that does not compress.
    let mut bytes = vec![0_u8; 50 * 1024 * 1024];
    let mut state = 0x9E37_79B9_7F4A_7C15_u64;
    for chunk in bytes.chunks_mut(8) {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        chunk.copy_from_slice(&state.to_le_bytes()[..chunk.len()]);
    }
    run(&work, "git", &["checkout", "--quiet", "-b", "large"]).await;
    std::fs::write(work.join("large.bin"), &bytes).expect("write");
    drop(bytes);
    run(&work, "git", &["add", "large.bin"]).await;
    run(&work, "git", &["commit", "--quiet", "-m", "large"]).await;
    let large = run(&work, "git", &["rev-parse", "HEAD"]).await;
    push("large").await;
    run(&work, "git", &["checkout", "--quiet", "main"]).await;
    let large_clone = dir.join("large-clone");
    run(
        dir,
        "git",
        &[
            "clone",
            "--quiet",
            "--branch",
            "large",
            &clone_url,
            large_clone.to_str().expect("utf-8"),
        ],
    )
    .await;
    assert_eq!(
        run(&large_clone, "git", &["rev-parse", "HEAD"]).await,
        large
    );
    assert_eq!(
        std::fs::metadata(large_clone.join("large.bin"))
            .expect("the large file")
            .len(),
        50 * 1024 * 1024
    );

    // Clone from a second walgit host with an empty cache: the bucket is the repository.
    let reader_port = free_port();
    let reader_config = walgit_config(dir, reader_port, s3_port, gateway_port, r#"["serve"]"#);
    let _reader = walgit(&reader_config, &logs.join("walgit-reader.log"));
    wait_for_port(
        reader_port,
        "second walgit",
        &logs.join("walgit-reader.log"),
    )
    .await;
    let location = repo["git_location"].as_str().expect("Git host location");
    let reader_url = format!("http://127.0.0.1:{reader_port}/{location}.git");
    let from_reader = dir.join("from-reader");
    run(
        dir,
        "git",
        &[
            "clone",
            "--quiet",
            &reader_url,
            from_reader.to_str().expect("utf-8"),
        ],
    )
    .await;
    assert_eq!(
        run(&from_reader, "git", &["rev-parse", "HEAD"]).await,
        second
    );

    // The ref updates, once each, in push order.
    let start = Instant::now();
    let updates = loop {
        let events: Value = http
            .get(format!("{base}/-/api/subscribers/refs/events?limit=500"))
            .bearer_auth(token())
            .send()
            .await
            .expect("answers")
            .json()
            .await
            .expect("json");
        let updates: Vec<(String, String, String)> = events
            .as_array()
            .expect("a list")
            .iter()
            // Signature checks of the same pushes are `ref.*` events too.
            .filter(|received| received["event"]["type"] == "ref.updated")
            // The browsing check's own branch.
            .filter(|received| received["event"]["data"]["ref_name"] != "refs/heads/jj")
            .map(|received| {
                let data = &received["event"]["data"];
                let text = |key: &str| data[key].as_str().unwrap_or_default().to_owned();
                (text("action"), text("ref_name"), text("new"))
            })
            .collect();
        if updates.len() >= 5 {
            break updates;
        }
        assert!(
            start.elapsed() < DEADLINE,
            "ref events so far: {updates:?}; walgit log:\n{}",
            std::fs::read_to_string(logs.join("walgit.log")).unwrap_or_default()
        );
        tokio::time::sleep(Duration::from_millis(250)).await;
    };
    let zero = "0".repeat(40);
    assert_eq!(
        updates,
        vec![
            (
                "create".to_owned(),
                "refs/heads/main".to_owned(),
                first.clone()
            ),
            (
                "create".to_owned(),
                "refs/heads/topic".to_owned(),
                first.clone()
            ),
            (
                "update".to_owned(),
                "refs/heads/main".to_owned(),
                second.clone()
            ),
            ("delete".to_owned(), "refs/heads/topic".to_owned(), zero),
            (
                "create".to_owned(),
                "refs/heads/large".to_owned(),
                large.clone()
            ),
        ]
    );

    // The repository's activity: its event log, newest first, a page at a time.
    let activity = |query: String| {
        let http = http.clone();
        let base = base.clone();
        async move {
            let response = http
                .get(format!(
                    "{base}/-/api/tree/acme/platform/api/-/activity{query}"
                ))
                .bearer_auth(token())
                .send()
                .await
                .expect("gateway answers");
            assert_eq!(response.status().as_u16(), 200);
            response.json::<Value>().await.expect("json")
        }
    };
    let page = activity("?n=2".to_owned()).await;
    let events = page["events"].as_array().expect("events");
    assert_eq!(events.len(), 2, "{page}");
    assert_eq!(page["more"], true, "{page}");
    let newest = events[0]["seq"].as_u64().expect("seq");
    assert!(newest > events[1]["seq"].as_u64().expect("seq"), "{page}");
    let all = activity(format!("?before={}&n=100", newest + 1)).await;
    let recorded: Vec<&Value> = all["events"]
        .as_array()
        .expect("events")
        .iter()
        .filter(|e| e["type"] == "ref.updated")
        .collect();
    assert!(
        recorded.iter().any(|e| e["data"]["ref_name"] == "refs/heads/topic"
            && e["data"]["action"] == "delete"),
        "{all}"
    );
    assert!(
        recorded.iter().any(|e| e["data"]["new"] == second.as_str()),
        "{all}"
    );
    // Pushes made with a Tartan token are attributed to its account.
    assert!(
        recorded
            .iter()
            .all(|e| e["data"]["pusher"] == account.as_str()),
        "{all}"
    );

    // The forge reads files at a commit through walgit, at the repository's location there.
    let (git_owner, git_name) = location.split_once('/').expect("owner/name");
    let walgit_client = WalgitClient::new(
        &format!("http://127.0.0.1:{walgit_port}"),
        Some(GIT_HOST_TOKEN.to_owned()),
    );
    let readme = walgit_client
        .read_file(git_owner, git_name, &second, "README.md")
        .await
        .expect("read a file");
    assert_eq!(readme.as_deref(), Some(&b"two\n"[..]));
    for (path, _, data) in &images {
        let blob = walgit_client
            .read_file(git_owner, git_name, &second, path)
            .await
            .expect("raw bytes");
        assert_eq!(blob.as_ref(), Some(data));
    }
    let missing = walgit_client
        .read_file(git_owner, git_name, &second, "tartan.cue")
        .await
        .expect("read a missing file");
    assert_eq!(missing, None);

    // It reads the commits a push introduced through its object cache, fetching a commit by
    // id, and tells an object walgit no longer serves from a failure.
    let walgit_client = walgit_client.with_cache(tartan_forge::GitCache::new(
        dir.join("state/probe-git"),
        tartan_forge::GIT_CACHE_MAX_BYTES,
    ));
    let walk = walgit_client
        .read_new_objects(git_owner, git_name, &second, &[], 1000, &|_| false)
        .await
        .expect("read the pushed objects");
    assert_eq!(walk.listed[0].0, second);
    assert_eq!(walk.raw.len(), walk.listed.len());
    let gone = walgit_client
        .read_new_objects(git_owner, git_name, &"1".repeat(40), &[], 1000, &|_| false)
        .await
        .expect_err("not served");
    assert!(
        gone.downcast_ref::<tartan_forge::ObjectNotServed>()
            .is_some(),
        "{gone:#}"
    );

    // A configuration pushed to main installs Issues through the module the forge synced: the
    // repository's module depends on Issues' module, and its tartan.cue unifies the entry with
    // Issues' #Extension.
    let modules = common::ModuleSource::default();
    modules.add_extension_modules();
    let report = common::sync(&modules.deployment(), &registry, &client, &extensions).await;
    let mut registered = report.registered.clone();
    registered.sort();
    assert_eq!(
        registered,
        vec![
            "issues.tartan.rawkode.academy@0.15.0",
            "kanban.tartan.rawkode.academy@0.4.8"
        ],
        "{report:?}"
    );
    std::fs::create_dir_all(work.join("cue.mod")).expect("mkdir");
    std::fs::write(work.join("cue.mod/module.cue"), common::repository_module()).expect("write");
    std::fs::write(work.join("tartan.cue"), ISSUES_CONFIG).expect("write");
    std::fs::create_dir_all(work.join("web")).expect("web directory");
    std::fs::write(work.join("web/env.cue"), "package cuenv\nname: \"web\"\n").expect("project");
    std::fs::write(
        work.join("web/tartan.cue"),
        r#"package tartan
extensions: "issues.tartan.rawkode.academy": settings: prefix: "WEB"
"#,
    )
    .expect("project prefix");
    run(
        &work,
        "git",
        &[
            "add",
            "cue.mod/module.cue",
            "tartan.cue",
            "web/env.cue",
            "web/tartan.cue",
        ],
    )
    .await;
    run(&work, "git", &["commit", "--quiet", "-m", "Install Issues"]).await;
    push("main").await;
    let start = Instant::now();
    loop {
        let listed: Value = http
            .get(format!("{base}/-/api/tree/acme/platform/api/-/extensions"))
            .bearer_auth(token())
            .send()
            .await
            .expect("answers")
            .json()
            .await
            .expect("json");
        if listed.to_string().contains("issues.tartan.rawkode.academy") {
            break;
        }
        assert!(
            start.elapsed() < DEADLINE,
            "Issues was not installed from the pushed tartan.cue: {listed}"
        );
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    let config_sha = run(&work, "git", &["rev-parse", "HEAD"]).await;
    // The same applied config hides the repository (and its private-only ancestor groups)
    // from discovery and direct reads.
    for path in [
        "acme",
        "acme/platform",
        "acme/platform/api",
        "acme/platform/api/-/extensions",
        "acme/platform/api/-/code/refs",
        "acme/platform/api/-/tools",
        "acme/platform/api/-/events",
        "acme/platform/api/-/extensions/issues.tartan.rawkode.academy/events",
        &format!("acme/platform/api/-/commits/{second}/impact"),
    ] {
        let response = http
            .get(format!("{base}/-/api/tree/{path}"))
            .send()
            .await
            .expect("answers");
        assert_eq!(response.status(), 404, "{path}");
    }
    for suffix in ["", "?flat=1"] {
        let listing = http
            .get(format!("{base}/-/api/tree{suffix}"))
            .send()
            .await
            .expect("answers");
        assert_eq!(listing.status(), 200);
        let body = listing.text().await.expect("listing");
        assert!(!body.contains("acme/platform"), "{suffix}: {body}");
    }
    // Git is asked to sign in, in the same words at both addresses.
    for service in ["git-upload-pack", "git-receive-pack"] {
        let mut answers = Vec::new();
        for url in [&clone_url, &bare_url] {
            let asked = http
                .get(format!("{url}/info/refs?service={service}"))
                .send()
                .await
                .expect("answers");
            assert_eq!(asked.status(), 401, "{url}");
            let challenges: Vec<_> = asked
                .headers()
                .get_all("www-authenticate")
                .iter()
                .cloned()
                .collect();
            answers.push((challenges, asked.text().await.expect("text")));
            let sent = http
                .post(format!("{url}/{service}"))
                .send()
                .await
                .expect("answers");
            assert_eq!(sent.status(), 401, "{url}");
        }
        assert_eq!(answers[0].0.len(), 2);
        assert_eq!(answers[0], answers[1]);
    }
    // What Git does not send is for the web.
    for page in ["", "/info/refs", "/git-upload-pack"] {
        let page = http
            .get(format!("{bare_url}{page}"))
            .send()
            .await
            .expect("answers");
        assert_eq!(page.status(), 200);
        assert_eq!(page.text().await.expect("text"), WEB_PAGE);
    }
    // The person who pushed the configuration is told the forge applied it.
    let start = Instant::now();
    let inbox = loop {
        let inbox: Value = http
            .get(format!("{base}/-/api/notifications?unread=true"))
            .bearer_auth(token())
            .send()
            .await
            .expect("answers")
            .json()
            .await
            .expect("json");
        let applied = inbox["notifications"]
            .as_array()
            .is_some_and(|list| list.iter().any(|n| n["reason"] == "config_applied"));
        if applied {
            break inbox;
        }
        assert!(
            start.elapsed() < DEADLINE,
            "the pusher was not notified that the configuration was applied: {inbox}"
        );
        tokio::time::sleep(Duration::from_millis(250)).await;
    };
    let applied = inbox["notifications"]
        .as_array()
        .expect("notifications")
        .iter()
        .find(|n| n["reason"] == "config_applied")
        .expect("applied");
    assert_eq!(applied["type"], "config.applied", "{inbox}");
    assert_eq!(applied["repo_path"], "acme/platform/api", "{inbox}");
    assert_eq!(applied["read"], false, "{inbox}");
    // Repository configuration can apply before cuenv discovery finishes.
    let started = Instant::now();
    loop {
        let listed: Value = http
            .get(format!(
                "{base}/-/api/tree/acme/platform/api/-/config/status"
            ))
            .bearer_auth(token())
            .send()
            .await
            .expect("projects answer")
            .json()
            .await
            .expect("projects");
        if listed["projects"]["commit"] == config_sha && listed["projects"]["state"] == "ready" {
            assert_eq!(listed["projects"]["count"], 1);
            break;
        }
        assert!(
            started.elapsed() < DEADLINE,
            "web was not discovered: {listed}"
        );
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    agent_reads_private_repository(&base, &config_sha).await;
    assert!(inbox["unread"].as_u64().unwrap_or_default() >= 1, "{inbox}");
    let marked: Value = http
        .post(format!("{base}/-/api/notifications/read"))
        .bearer_auth(token())
        .json(&json!({}))
        .send()
        .await
        .expect("answers")
        .json()
        .await
        .expect("json");
    assert_eq!(marked["unread"], 0, "{marked}");
    let anonymous = http
        .get(format!("{base}/-/api/notifications"))
        .send()
        .await
        .expect("answers");
    assert_eq!(anonymous.status(), 401);

    let issues = "/-/api/tree/acme/platform/api/-/extensions/issues.tartan.rawkode.academy";
    let created = api(
        &http,
        &base,
        &format!("{issues}/tools/create"),
        json!({"title": "Installed by Git", "properties": {"estimate": 2}}),
    )
    .await;
    assert_eq!(created["issue"]["number"], 1);
    assert_eq!(
        created["issue"]["properties"],
        json!({"status": "todo", "estimate": 2}),
        "{created}"
    );

    // A real push to a nested path. Only the last paragraph counts, even beyond the
    // usual 8 KiB preview. Only the qualified key can close the project issue.
    let web_tools = "/-/api/tree/acme/platform/api/-/projects/web/extensions/issues.tartan.rawkode.academy/tools";
    let web_issue = api(
        &http,
        &base,
        &format!("{web_tools}/create"),
        json!({"title":"The same number in web"}),
    )
    .await;
    assert_eq!(web_issue["issue"]["key"], "WEB-1");
    let message = format!(
        "Fix web\n\nCloses: #1\n\n{}\n\nCloses: acme/platform/api#WEB-1",
        "x".repeat(16_384)
    );
    run(
        &work,
        "git",
        &["commit", "--quiet", "--allow-empty", "-m", &message],
    )
    .await;
    let landed = run(&work, "git", &["rev-parse", "HEAD"]).await;
    push("main").await;
    let started = Instant::now();
    let closed = loop {
        let issue = api(
            &http,
            &base,
            &format!("{web_tools}/get"),
            json!({"key":"WEB-1"}),
        )
        .await;
        if issue["issue"]["state"] == "closed" {
            break issue;
        }
        if started.elapsed() >= DEADLINE {
            let recent = activity("?n=30".to_owned()).await;
            let updated = recent["events"]
                .as_array()
                .expect("events")
                .iter()
                .find(|e| e["type"] == "ref.updated" && e["data"]["new"] == landed);
            let root = api(
                &http,
                &base,
                &format!("{issues}/render/issues"),
                json!({"route":""}),
            )
            .await;
            panic!(
                "WEB-1 stayed open: {issue}, update: {updated:?}, Issues: {}",
                root["root"]["children"][0]
            );
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    };
    assert_eq!(closed["comments"].as_array().expect("comments").len(), 1);
    assert_eq!(closed["comments"][0]["author"]["id"], account);
    assert!(
        closed["comments"][0]["body"]
            .as_str()
            .expect("body")
            .contains(&landed)
    );
    let unchanged = api(
        &http,
        &base,
        &format!("{issues}/tools/get"),
        json!({"number":1}),
    )
    .await;
    assert_eq!(unchanged["issue"]["state"], "open");
    assert_eq!(unchanged["comments"], json!([]));

    // Deleting the repository drops its Git storage on walgit and its Issues data, and frees
    // its path for a new, empty repository.
    let location = repo["git_location"].as_str().expect("location").to_owned();
    let on_walgit = format!("http://127.0.0.1:{walgit_port}/{location}/api");
    let stored = http
        .get(&on_walgit)
        .bearer_auth(GIT_HOST_TOKEN)
        .send()
        .await
        .expect("walgit answers");
    assert!(stored.status().is_success(), "{}", stored.status());
    let deleted = http
        .delete(format!("{base}/-/api/tree/acme/platform/api"))
        .bearer_auth(token())
        .send()
        .await
        .expect("answers");
    assert_eq!(deleted.status().as_u16(), 204);
    let gone = http
        .get(&on_walgit)
        .bearer_auth(GIT_HOST_TOKEN)
        .send()
        .await
        .expect("walgit answers");
    assert_eq!(gone.status().as_u16(), 404, "walgit dropped the repository");
    let missing = http
        .get(format!("{base}/-/api/tree/acme/platform/api"))
        .bearer_auth(token())
        .send()
        .await
        .expect("answers");
    assert_eq!(missing.status().as_u16(), 404);
    let again = api(
        &http,
        &base,
        "/-/api/tree/acme/platform",
        json!({"kind": "repo", "slug": "api"}),
    )
    .await;
    assert_ne!(again["git_location"], repo["git_location"]);
    let listed: Value = http
        .get(format!("{base}/-/api/tree/acme/platform/api/-/extensions"))
        .bearer_auth(token())
        .send()
        .await
        .expect("answers")
        .json()
        .await
        .expect("json");
    assert_eq!(listed, json!([]), "the new repository installs nothing");
    let fresh = work.join("fresh");
    let cloned = Command::new("git")
        .args(["-c", &auth, "clone", "--quiet", &clone_url])
        .arg(&fresh)
        .output()
        .await
        .expect("git runs");
    assert!(
        cloned.status.success(),
        "{}",
        String::from_utf8_lossy(&cloned.stderr)
    );
    let log = Command::new("git")
        .args(["log", "--oneline"])
        .current_dir(&fresh)
        .output()
        .await
        .expect("git runs");
    assert!(
        !log.status.success() || log.stdout.is_empty(),
        "the new repository has none of the old history"
    );

    let writer = common::admin_token(
        &client,
        &identity.owner,
        vec![TokenScope::Read, TokenScope::Write],
    )
    .await;
    // Before the pull requests, whose modules the contributors need too.
    unaffected::unaffected(&http, &base, dir, &runner, async |modules| {
        common::sync(&modules.deployment(), &registry, &client, &extensions).await
    })
    .await;
    pulls::pulls(&http, &base, dir, &writer, &runner, async |modules| {
        common::sync(&modules.deployment(), &registry, &client, &extensions).await
    })
    .await;
    let session = async |user: &str| {
        common::cli_session_at(&base, &identity.devnet, &client, &common::subject_ref(user)).await
    };
    let user = async |user: &str| common::sign_in_oidc(&base, user, "/", None).await.session();
    let alice_browser = user("alice").await;
    sign_in::sign_in(
        &base,
        identity.devnet.url(),
        &alice_browser,
        &user("bob").await,
    )
    .await;
    let sessions = contributors::Sessions {
        alice: session("alice").await,
        alice_browser,
        bob: session("bob").await,
        carol: session("carol").await,
    };
    let reviewers = approvals::Sessions {
        alice: sessions.alice.clone(),
        alice_browser: sessions.alice_browser.clone(),
        bob_browser: user("bob").await,
        carol: sessions.carol.clone(),
        carol_browser: user("carol").await,
    };
    contributors::contributors(&http, &base, dir, token(), &runner, sessions).await;
    approvals::approvals(&http, &base, dir, token(), reviewers, async |modules| {
        common::sync(&modules.deployment(), &registry, &client, &extensions).await
    })
    .await;
    releases::releases(&http, &base, dir, &identity, async |modules| {
        common::sync(&modules.deployment(), &registry, &client, &extensions).await
    })
    .await;
    imports::refresh(&http, &base, dir).await;
    mirrors::mirrors(&http, &base, dir, async |modules| {
        common::sync(&modules.deployment(), &registry, &client, &extensions).await
    })
    .await;
    actors.shutdown().await;
}
