//! Real OAuth endpoint, actors, event logs and signed requests. Only the recipient is in memory.
//! Keep this in the test build so no gateway option can switch off outbound HTTPS validation.

#[path = "../../../tests/common/mod.rs"]
mod common;

use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;

use async_trait::async_trait;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use hmac::{Hmac, Mac};
use reqwest::StatusCode;
use serde_json::{Value, json};
use sha2::Sha256;
use tartan_config::deployment::Readers;
use tartan_forge::{
    CancelCiRun, IngestRefUpdate,
    ci::{FakeRunnerBackend, FakeScript},
    ci_ledger_handle, identity_handle,
    mcp_webhooks::Delivery,
};
use tartan_identity_api::SignInOidc;

use super::super::callback::{Failure, Request, Transport};
use crate::{GatewayState, extension_files::ExtensionFiles, router};
use common::{Forge, PROVIDER, mcp};

const REPO: &str = "acme/web";
const BRANCH: &str = "repository.default_branch.updated";
const CALLBACK: &str = "https://receiver.example/subscriber?private=callback";
const KEY: [u8; 32] = [7; 32];

#[derive(Default)]
struct Receiver {
    requests: Mutex<Vec<reqwest::Request>>,
    fail_next: AtomicBool,
}

impl Receiver {
    fn take(&self) -> Vec<reqwest::Request> {
        std::mem::take(&mut *self.requests.lock().expect("requests"))
    }
}

fn verified(request: &reqwest::Request, secret: &[u8], subscription: &str) -> Value {
    let headers = request.headers();
    assert_eq!(headers["x-mcp-subscription-id"], subscription);
    let body = request
        .body()
        .and_then(reqwest::Body::as_bytes)
        .expect("body");
    let mut mac = Hmac::<Sha256>::new_from_slice(secret).expect("key");
    mac.update(headers["webhook-id"].as_bytes());
    mac.update(b".");
    mac.update(headers["webhook-timestamp"].as_bytes());
    mac.update(b".");
    mac.update(body);
    let expected = format!("v1,{}", STANDARD.encode(mac.finalize().into_bytes()));
    assert!(
        headers["webhook-signature"]
            .to_str()
            .expect("signature")
            .split(' ')
            .any(|s| s == expected)
    );
    let event: Value = serde_json::from_slice(body).expect("event JSON");
    if event["type"] != "verification" {
        assert_eq!(
            event["eventId"],
            headers["webhook-id"].to_str().expect("id")
        );
    }
    event
}

#[async_trait]
impl Transport for Receiver {
    async fn post(&self, request: Request<'_>) -> Result<(StatusCode, Vec<u8>), Failure> {
        assert_eq!(request.url.as_str(), CALLBACK);
        let response = if request.verification {
            let body: Value = serde_json::from_slice(&request.body).expect("challenge");
            let echo = json!({"challenge":body["challenge"]});
            (StatusCode::OK, echo.to_string().into_bytes())
        } else if self.fail_next.swap(false, Ordering::SeqCst) {
            (StatusCode::SERVICE_UNAVAILABLE, vec![])
        } else {
            (StatusCode::ACCEPTED, vec![])
        };
        let signed = request
            .signed(&reqwest::Client::new())
            .build()
            .expect("request");
        self.requests.lock().expect("requests").push(signed);
        Ok(response)
    }
}

async fn gateway(forge: &Forge, receiver: Arc<Receiver>) -> (String, GatewayState) {
    let mut access = forge
        .identity
        .access(mcp::ORIGIN, Readers::SignedIn, forge.clock.clone());
    let config = Arc::get_mut(&mut access).expect("gateway");
    config.enable_mcp(None, mcp::CALLBACK).expect("MCP");
    config
        .enable_mcp_webhooks(&STANDARD.encode([42; 32]))
        .expect("key");
    config
        .mcp
        .as_mut()
        .expect("MCP")
        .webhooks
        .as_mut()
        .expect("webhooks")
        .transport = receiver;
    let state = GatewayState {
        client: forge.client.clone(),
        access,
        webhook_secret: Arc::from(common::WEBHOOK_SECRET),
        registry: forge.registry.clone(),
        files: ExtensionFiles::new(forge.proofs.clone()),
        tree: Arc::default(),
        web_dir: None,
        imports: Default::default(),
        ci_self_issuer: None,
        ci_job_signer: None,
        refused_crawlers: Arc::default(),
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("listen");
    let base = format!("http://{}", listener.local_addr().expect("origin"));
    common::serve(listener, router(state.clone()));
    (base, state)
}

struct Connector {
    base: String,
    access: String,
    account: String,
    cookie: String,
}

impl Connector {
    async fn sign_in(forge: &Forge, base: &str, person: &str, write: bool) -> Self {
        let identity = identity_handle(&forge.client).expect("identity");
        let login = identity
            .send(SignInOidc {
                provider: PROVIDER.into(),
                subject: person.into(),
                name: None,
                email: None,
                username: None,
                device: None,
            })
            .await
            .expect("signed in");
        let cookie = format!("{}={}", mcp::COOKIE, login.session.secret);
        let scope = if write {
            "repo:read repo:write"
        } else {
            "repo:read"
        };
        let response = mcp::authorize(base, &cookie, scope).await;
        assert_eq!(response["scope"], scope);
        Self {
            base: base.into(),
            access: response["access_token"]
                .as_str()
                .expect("access token")
                .into(),
            account: login.session.account,
            cookie,
        }
    }

    async fn rpc(&self, method: &str, params: &Value) -> Value {
        common::browser()
            .post(format!("{}/mcp", self.base))
            .bearer_auth(&self.access)
            .json(&json!({"jsonrpc":"2.0","id":1,"method":method,"params":params}))
            .send()
            .await
            .expect("MCP")
            .error_for_status()
            .expect("authenticated")
            .json()
            .await
            .expect("response")
    }

    async fn ok(&self, method: &str, params: &Value) -> Value {
        let response = self.rpc(method, params).await;
        assert!(response["error"].is_null(), "{method} {response}");
        response["result"].clone()
    }
}

fn params(name: &str, arguments: Value) -> Value {
    json!({"name":name,"arguments":arguments,"delivery":{
        "mode":"webhook","url":CALLBACK,"secret":format!("whsec_{}",STANDARD.encode(KEY))
    },"cursor":null})
}

async fn next(state: &GatewayState) -> Delivery {
    super::claim(state)
        .await
        .expect("claim")
        .expect("due webhook")
}

async fn drain(state: &GatewayState) {
    for _ in 0..16 {
        let Some(claim) = super::claim(state).await.expect("claim") else {
            return;
        };
        super::process(state, claim).await;
    }
    panic!("worker did not become idle");
}

/// Existing clients can still resume from the same source position. Extension feeds must
/// remain metadata-only even when a typed webhook includes the pull number and head.
async fn check_polling(owner: &Connector, sub: &Value, event: &Value, extension: Option<&str>) {
    let (source, after) = crate::mcp_server::decode_cursor(sub["cursor"].as_str().expect("cursor"))
        .expect("source position");
    let mut args = json!({"repository":REPO});
    let name = if let Some(id) = extension {
        args["extension"] = json!(id);
        "extension.event"
    } else {
        "repository.event"
    };
    let poll = json!({"name":name, "arguments":args, "cursor":sub["cursor"]});
    let page = owner.ok("events/poll", &poll).await;
    assert_eq!(page["truncated"], false);
    let polled = page["events"]
        .as_array()
        .expect("events")
        .iter()
        .find(|row| row["eventId"] == event["eventId"])
        .expect("polled event");
    assert_eq!(polled["timestamp"], event["timestamp"]);

    args["source"] = json!(source);
    args["after"] = json!(after);
    let read = json!({"name":"read_events", "arguments":args});
    let result = owner.ok("tools/call", &read).await;
    let feed = &result["structuredContent"];
    assert_eq!(feed["source"], source);
    let row = feed["events"]
        .as_array()
        .expect("events")
        .iter()
        .find(|row| row["id"] == event["eventId"])
        .expect("read_events row");
    assert_eq!(polled["data"]["seq"], row["seq"]);
    if extension.is_some() {
        assert!(row.get("data").is_none());
        assert!(polled["data"].get("data").is_none());
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn authenticated_webhooks_over_durable_feeds() {
    let runner = Arc::new(FakeRunnerBackend::new());
    runner.set_default_script(FakeScript::Hanging);
    let mut forge = Forge::start_with_runner("mcp-events", runner).await;
    forge
        .ok("/-/api/tree", json!({"kind":"group","slug":"acme"}))
        .await;
    for slug in ["web", "other"] {
        forge
            .ok("/-/api/tree/acme", json!({"kind":"repo","slug":slug}))
            .await;
    }
    let receiver = Arc::new(Receiver::default());
    let (base, state) = gateway(&forge, receiver.clone()).await;
    let owner = Connector::sign_in(&forge, &base, "alice", true).await;
    let reader = Connector::sign_in(&forge, &base, "bob", false).await;
    let init = owner.ok("initialize", &json!({})).await;
    assert!(init["capabilities"]["events"].is_object());
    let list = owner.ok("events/list", &json!({})).await;
    assert_eq!(list["events"].as_array().expect("catalog").len(), 7);
    let mut sub = params(BRANCH, json!({"repository":REPO}));
    let mut unsafe_url = sub.clone();
    unsafe_url["delivery"]["url"] = json!("https://127.0.0.1/private");
    assert_eq!(
        owner.rpc("events/subscribe", &unsafe_url).await["error"]["code"],
        -32015
    );
    let builds = params("ci.run.created", json!({"repository":REPO}));
    assert_eq!(
        reader.rpc("events/subscribe", &builds).await["error"]["code"],
        -32024
    );
    assert!(receiver.take().is_empty());

    // Subscription starts at the current tip. Cache the verified callback only for this owner.
    forge.push_config(REPO, None).await;
    let initial = owner.ok("events/subscribe", &sub).await;
    let id = initial["id"].as_str().expect("id");
    let challenge = receiver.take();
    assert_eq!(challenge.len(), 1);
    assert_eq!(verified(&challenge[0], &KEY, id)["type"], "verification");
    sub["cursor"] = initial["cursor"].clone();
    assert_eq!(owner.ok("events/subscribe", &sub).await["id"], id);
    assert!(receiver.take().is_empty());
    forge
        .push_branch(REPO, "refs/heads/topic", "package tartan")
        .await;
    forge.push_config("acme/other", None).await;
    drain(&state).await;
    assert!(receiver.take().is_empty(), "nonmatching updates");
    let commit = forge.push_config(REPO, None).await;
    forge.clock.advance(Duration::from_secs(6));
    receiver.fail_next.store(true, Ordering::SeqCst);
    let pending = next(&state).await;
    assert!(!pending.sealed.contains(CALLBACK));
    assert!(super::claim(&state).await.expect("second worker").is_none());
    super::process(&state, pending).await;
    let failed = receiver.take();
    assert_eq!(failed.len(), 1);
    let event = verified(&failed[0], &KEY, id);
    assert_eq!(
        event["data"],
        json!({"repository":REPO,"ref":"refs/heads/main","commit":commit})
    );
    assert_eq!(event["name"], BRANCH);
    check_polling(&owner, &initial, &event, None).await;

    // A refresh cannot skip the pending delivery. Simulate a crash while holding a claim, then
    // a second gateway using only the shared key and durable actor state.
    sub["cursor"] = event["cursor"].clone();
    sub["delivery"]["secret"] = json!(format!("whsec_{}", STANDARD.encode([8; 32])));
    let refreshed = owner.ok("events/subscribe", &sub).await;
    assert_eq!(refreshed["id"], id);
    assert_ne!(refreshed["cursor"], event["cursor"]);
    forge.clock.advance(Duration::from_secs(2));
    let abandoned = next(&state).await;
    assert_eq!(abandoned.failures, 1);
    forge.restart_actors().await;
    let (_, restarted) = gateway(&forge, receiver.clone()).await;
    assert!(
        super::claim(&restarted)
            .await
            .expect("durable lease")
            .is_none()
    );
    forge.clock.advance(Duration::from_secs(61));
    // A worker that hasn't posted yet must reload the refreshed configuration.
    let outdated = next(&restarted).await;
    owner.ok("events/subscribe", &sub).await;
    super::process(&restarted, outdated).await;
    assert!(receiver.take().is_empty());
    // A refresh racing a successful POST must not discard the acknowledgement.
    let sending = next(&restarted).await;
    let progress = super::deliver(&restarted, &sending)
        .await
        .expect("retry delivered");
    owner.ok("events/subscribe", &sub).await;
    assert!(super::claim(&state).await.expect("lease").is_none());
    super::save_progress(
        &restarted,
        super::Finish {
            lease: sending.lease,
            progress,
        },
    )
    .await
    .expect("ack");
    drain(&restarted).await;
    let retry = receiver.take();
    assert_eq!(retry.len(), 1);
    assert_eq!(verified(&retry[0], &KEY, id), event);
    assert_eq!(verified(&retry[0], &[8; 32], id), event);
    assert_ne!(
        failed[0].headers()["webhook-timestamp"],
        retry[0].headers()["webhook-timestamp"]
    );
    super::process(&state, abandoned).await;
    assert!(receiver.take().is_empty(), "a stale worker cannot deliver");
    sub["cursor"] = initial["cursor"].clone();
    // Nonmatching source records (e.g. signature checks) may also have advanced the cursor.
    let refreshed = owner.ok("events/subscribe", &sub).await;
    let position = |v: &Value| {
        crate::mcp_server::decode_cursor(v["cursor"].as_str().expect("cursor")).expect("position")
    };
    let (feed, through) = position(&refreshed);
    let (source, delivered) = position(&event);
    assert_eq!(feed, source);
    assert!(through >= delivered);
    let mut remove = sub.clone();
    remove["delivery"]
        .as_object_mut()
        .expect("delivery")
        .remove("secret");
    reader.ok("events/unsubscribe", &remove).await;
    forge.clock.advance(Duration::from_secs(6));
    let pending = next(&state).await;
    assert_eq!(pending.after, through);
    for _ in 0..2 {
        assert_eq!(owner.ok("events/unsubscribe", &remove).await, json!({}));
    }
    forge.push_config(REPO, None).await;
    super::process(&state, pending).await;
    assert!(receiver.take().is_empty());

    // Expiry stops delivery. A client can recover missed events from its last saved cursor.
    sub["cursor"] = event["cursor"].clone();
    sub["ttlMs"] = json!(5000);
    sub["delivery"]["secret"] = json!(format!("whsec_{}", STANDARD.encode(KEY)));
    owner.ok("events/subscribe", &sub).await;
    receiver.take();
    forge.clock.advance(Duration::from_secs(6));
    assert!(super::claim(&state).await.expect("expired").is_none());
    sub["ttlMs"] = Value::Null;
    owner.ok("events/subscribe", &sub).await;
    receiver.take();
    let shutdown = tokio_util::sync::CancellationToken::new();
    let worker = super::spawn_mcp_webhooks(state.clone(), shutdown.clone()).expect("worker");
    forge
        .until(
            "background replay",
            async || json!(receiver.requests.lock().expect("requests").len()),
            |n| n != 0,
        )
        .await;
    shutdown.cancel();
    worker.await.expect("worker stopped");
    let replay = receiver.take();
    assert_eq!(replay.len(), 1);
    assert_ne!(verified(&replay[0], &KEY, id)["eventId"], event["eventId"]);
    owner.ok("events/unsubscribe", &remove).await;

    typed_events(&forge, &state, &owner, &receiver).await;

    // A public repository can become private between the claim and the send.
    let watch = params(BRANCH, json!({"repository":REPO}));
    reader.ok("events/subscribe", &watch).await;
    receiver.take();
    let pending = next(&state).await;
    let sha = forge
        .push_config(REPO, Some("package tartan\nprivate: true\n"))
        .await;
    forge
        .until(
            "private config",
            async || forge.get("/-/api/tree/acme/web/-/config/status").await.1,
            |v| v["applied"]["commit"] == sha,
        )
        .await;
    super::process(&state, pending).await;
    assert_eq!(
        reader.rpc("events/subscribe", &watch).await["error"]["code"],
        -32023
    );
    assert!(receiver.take().is_empty());

    owner.ok("events/subscribe", &watch).await;
    receiver.take();
    let pending = next(&state).await;
    let connector = mcp::connector(&base, &owner.cookie).await;
    mcp::disconnect(&base, &owner.cookie, &connector).await;
    forge.push_config(REPO, None).await;
    super::process(&state, pending).await;
    assert!(receiver.take().is_empty());
    assert!(
        super::claim(&state)
            .await
            .expect("no more subscriptions")
            .is_none()
    );
    forge.stop().await;
}

const PULLS: &str = "pulls.tartan.rawkode.academy";
const BUILDS: &str = "cuenv-build.tartan.rawkode.academy";

async fn get(owner: &Connector, extension: &str, arguments: Value) -> Value {
    let request = json!({"name":"call_extension_tool","arguments":{
        "repository":REPO,"extension":extension,"tool":"get","arguments":arguments
    }});
    owner.ok("tools/call", &request).await["structuredContent"].clone()
}

async fn typed_events(forge: &Forge, state: &GatewayState, owner: &Connector, receiver: &Receiver) {
    let packages = std::env::var_os("TARTAN_MODULE_SOURCE").is_some();
    let mut config = "package tartan\n".to_owned();
    if packages {
        for name in ["TARTAN_PULLS_PACKAGE", "TARTAN_CUENV_BUILD_PACKAGE"] {
            let package = common::package(name);
            forge
                .modules
                .publish(&package, &package.manifest.raw, None)
                .await;
            config.push_str(&format!(
                "extensions: {}: {{version: {:?}, settings: {{}}}}\n",
                package.manifest.raw["id"], package.manifest.version
            ));
        }
        assert_eq!(forge.sync().await.registered.len(), 2);
    }
    let tip = forge
        .push_files(
            REPO,
            &[
                ("cue.mod/module.cue", common::PLAIN_MODULE),
                ("tartan.cue", &config),
                (
                    "web/env.cue",
                    "package cuenv\nname: \"web\"\nci: providers: [\"tartan\"]\nci: pipelines: test: when: manual: true\n",
                ),
            ],
        )
        .await;
    forge
        .git
        .mains
        .lock()
        .expect("mains")
        .insert(REPO.into(), tip.clone());
    forge
        .until(
            "web project",
            async || forge.get("/-/api/tree/acme/web/-/projects/web").await.1,
            |v| v["name"] == "web",
        )
        .await;
    if packages {
        pull_events(forge, state, owner, receiver, &tip).await;
    }
    let created = params("ci.run.created", json!({"repository":REPO,"project":"web"}));
    let started = owner.ok("events/subscribe", &created).await;
    receiver.take();
    let node = forge.get("/-/api/tree/acme/web").await.1;
    let ledger = ci_ledger_handle(
        &forge.client,
        node["id"].as_str().expect("repository"),
        None,
    )
    .expect("ledger");
    let run = ledger
        .send(IngestRefUpdate {
            host_seq: 1000,
            ref_name: "refs/heads/main".into(),
            old_sha: "0".repeat(40),
            new_sha: tip.clone(),
            project_name: "web".into(),
            project_root: "web".into(),
            pipeline_name: "test".into(),
            inputs: Default::default(),
            environment: None,
        })
        .await
        .expect("ingest")
        .expect("created")
        .run
        .run_id;
    drain(state).await;
    let sent = receiver.take();
    assert_eq!(sent.len(), 1);
    let run_event = verified(&sent[0], &KEY, started["id"].as_str().expect("id"));
    assert_eq!(
        run_event["data"],
        json!({"repository":REPO,"project":"web","head_sha":tip,
        "run_id":run,"state":"queued"})
    );
    owner.ok("events/unsubscribe", &created).await;
    let finished = params(
        "ci.attempt.completed",
        json!({"repository":REPO,"project":"web",
        "run_id":run,"head_sha":tip,"outcome":"cancelled"}),
    );
    let id = owner.ok("events/subscribe", &finished).await;
    receiver.take();
    ledger
        .send(CancelCiRun {
            run_id: run.clone(),
            requested_by: owner.account.clone(),
            reason: Some("private reason".into()),
        })
        .await
        .expect("cancel");
    drain(state).await;
    let sent = receiver.take();
    assert_eq!(sent.len(), 1);
    let done = verified(&sent[0], &KEY, id["id"].as_str().expect("id"));
    assert_eq!(
        done["data"],
        json!({"repository":REPO,"project":"web","run_id":run,
        "head_sha":tip,"outcome":"cancelled","attempt":1})
    );
    owner.ok("events/unsubscribe", &finished).await;
    if packages {
        let response = forge
            .until(
                "Cuenv Build get",
                async || get(owner, BUILDS, json!({"run_id":run})).await,
                |v| v["build"]["run"]["state"] == "cancelled",
            )
            .await;
        assert_eq!(response["build"]["run"]["run_id"], run);
    }
}

async fn pull_events(
    forge: &Forge,
    state: &GatewayState,
    owner: &Connector,
    receiver: &Receiver,
    base: &str,
) {
    let head = forge.git.insert(
        REPO,
        "commit",
        common::commit_bytes(&[base], "topic", 1_700_000_000),
    );
    forge
        .git
        .branches
        .lock()
        .expect("branches")
        .insert((REPO.into(), "topic".into()), head.clone());
    forge
        .push_ref(REPO, "refs/heads/topic", &"0".repeat(40), &head)
        .await;
    let watch = params(
        "pull.updated",
        json!({"repository":REPO,"number":1,"head_sha":head,"state":"open"}),
    );
    let sub = owner.ok("events/subscribe", &watch).await;
    receiver.take();
    let path = format!("/-/api/tree/{REPO}/-/extensions/{PULLS}/tools");
    let opened = forge
        .ok(
            &format!("{path}/open"),
            json!({
                "head":"topic","title":"private title","draft":true
            }),
        )
        .await;
    assert_eq!(opened["pull"]["number"], 1);
    forge
        .ok(&format!("{path}/ready"), json!({"number":1}))
        .await;
    drain(state).await;
    let sent = receiver.take();
    assert_eq!(sent.len(), 1);
    let event = verified(&sent[0], &KEY, sub["id"].as_str().expect("id"));
    assert_eq!(
        event["data"],
        json!({"repository":REPO,"number":1,"head_sha":head,"state":"open"})
    );
    let response = get(owner, PULLS, json!({"number":1})).await;
    check_polling(owner, &sub, &event, Some(PULLS)).await;
    assert_eq!(response["pull"]["state"], "open", "{response}");
    assert_eq!(response["pull"]["head_sha"], head);
    owner.ok("events/unsubscribe", &watch).await;
}
