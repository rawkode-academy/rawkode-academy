//! Full offline E2E suite for M3 Native Namespace Compute adapter:
//! - Gateway `self_issuer` OIDC discovery (`/.well-known/openid-configuration`) & JWKS
//!   (`/-/oidc/jwks.json`) verified cryptographically end-to-end by mock Namespace IAM, with zero
//!   conflict against `/-/auth/jwks.json` and `/.well-known/oauth-*`
//! - Full `CiLedger` + `CiControl` + `NamespaceRunnerBackend` E2E against mock ComputeService /
//!   CommandService:
//!   - normal pass (`passed`)
//!   - zero-work (`passed_no_work`)
//!   - ambiguous `CreateInstance` -> `find_by_attempt` recovery
//!   - cancel
//!   - deadline timeout
//!   - no machine to give
//!   - oversized / corrupt / tampered report rejection (`report_invalid`)
//!   - orphan sweeper reaping unknown, terminal, and expired instances while preserving live ones
//!   - stop/drain failback leaving 0 active slots and 0 managed instances.

#![allow(clippy::unwrap_used)]

mod common;

use std::collections::{BTreeMap, VecDeque};
use std::os::unix::fs::PermissionsExt as _;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use anyhow::Result;
use async_trait::async_trait;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::routing::post;
use axum::{Json, Router};
use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use chrono::{DateTime, Utc};
use p256::ecdsa::signature::Verifier as _;
use p256::ecdsa::{Signature, VerifyingKey};
use rivetkit::Registry;
use serde_json::{Value, json};
use tartan::ci_oidc::{CI_OIDC_DISCOVERY_PATH, CI_OIDC_JWKS_PATH};
use tartan::ci_runtime::build_ci_runtime;
use tartan::ci_sweeper::sweep_orphans_once;
use tartan::{GatewayState, RegistryStore, router};
use tartan_attempt_bootstrap::{
    BootstrapEnvelope, BootstrapLaunchSpec, MAX_REPORT_BYTES, RESULT_TOKEN_ENV_VAR,
};
use tartan_config::deployment::{
    CiBackendConfig, CiDeploymentConfig, NamespaceAuthConfig, NamespaceBackendConfig,
    OidcTokenProviderConfig, Readers,
};
use tartan_forge::{
    CiAdmissionsStatus, CiCheckView, CiRunDetail, Clock, Extensions, GitBrowser, GitObjectReader,
    GitRepoAdmin, GitTreeReader, ReadEvents, ReconcileCi, Services, ci_control_handle,
    ci_ledger_handle, install_services, register_actors,
};
use tartan_identity_api::TokenScope;
use tartan_runner_namespace::{
    LABEL_ATTEMPT_ID, LABEL_FORGE_ID, LABEL_MANAGED, LABEL_REPO_ID, LABEL_RUN_ID,
};
use tempfile::TempDir;
use tokio::net::TcpListener;
use tokio::sync::Mutex;

const WEBHOOK_SECRET: &[u8] = b"test-m3-webhook-secret";
const SHA_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const SHA_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const SHA_C: &str = "cccccccccccccccccccccccccccccccccccccccc";
const RUNNER_IMAGE: &str = "nscr.io/dbjdlqg1sjeoq/tartan-ci-pilot@sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const FORGE_ID: &str = "m3-e2e-forge";
const TENANT_ID: &str = "dbjdlqg1sjeoq";

#[derive(Default)]
struct NoopGitHost;

#[async_trait]
impl GitRepoAdmin for NoopGitHost {
    async fn create_repo(&self, _owner: &str, _name: &str) -> Result<()> {
        Ok(())
    }

    async fn delete_repo(&self, _owner: &str, _name: &str) -> Result<()> {
        Ok(())
    }

    fn clone_url(&self, owner: &str, name: &str) -> String {
        format!("http://git.test/{owner}/{name}.git")
    }
}

#[async_trait]
impl GitTreeReader for NoopGitHost {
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
impl GitObjectReader for NoopGitHost {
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

impl GitBrowser for NoopGitHost {}

#[derive(Clone, Debug)]
enum MockRunBehavior {
    Pass,
    PassedNoWork,
    AmbiguousCreatePass,
    Hanging,
    QuotaExceeded,
    OversizedReport,
    CorruptReport,
    TamperedShaReport,
}

#[derive(Clone, Debug)]
struct MockInstance {
    instance_id: String,
    status: String,
    created_at: String,
    deadline: String,
    labels: BTreeMap<String, String>,
    behavior: MockRunBehavior,
    destroyed: bool,
}

struct MockNamespaceState {
    forge_id: String,
    gateway_base: Mutex<Option<String>>,
    clock: Arc<common::TestClock>,
    http: reqwest::Client,
    next_id: AtomicU64,
    next_tok: AtomicU64,
    valid_tokens: Mutex<Vec<String>>,
    iam_exchanges: AtomicU64,
    queued_behaviors: Mutex<VecDeque<MockRunBehavior>>,
    instances: Mutex<BTreeMap<String, MockInstance>>,
    create_payloads: Mutex<Vec<Value>>,
    destroyed_ids: Mutex<Vec<String>>,
}

impl MockNamespaceState {
    fn new(forge_id: String, clock: Arc<common::TestClock>) -> Arc<Self> {
        Arc::new(Self {
            forge_id,
            gateway_base: Mutex::new(None),
            clock,
            http: reqwest::Client::new(),
            next_id: AtomicU64::new(0),
            next_tok: AtomicU64::new(0),
            valid_tokens: Mutex::new(Vec::new()),
            iam_exchanges: AtomicU64::new(0),
            queued_behaviors: Mutex::new(VecDeque::new()),
            instances: Mutex::new(BTreeMap::new()),
            create_payloads: Mutex::new(Vec::new()),
            destroyed_ids: Mutex::new(Vec::new()),
        })
    }

    async fn push_behavior(&self, b: MockRunBehavior) {
        self.queued_behaviors.lock().await.push_back(b);
    }

    async fn inject_leaked_instance(
        &self,
        instance_id: &str,
        repo_id: &str,
        run_id: &str,
        attempt_id: &str,
        deadline_ms: i64,
    ) {
        let mut labels = BTreeMap::new();
        labels.insert(LABEL_MANAGED.to_owned(), "true".to_owned());
        labels.insert(LABEL_FORGE_ID.to_owned(), self.forge_id.clone());
        labels.insert(LABEL_REPO_ID.to_owned(), repo_id.to_owned());
        labels.insert(LABEL_RUN_ID.to_owned(), run_id.to_owned());
        labels.insert(LABEL_ATTEMPT_ID.to_owned(), attempt_id.to_owned());
        let created_at = DateTime::<Utc>::from_timestamp_millis(self.clock.now_ms())
            .expect("ts")
            .to_rfc3339();
        let deadline = DateTime::<Utc>::from_timestamp_millis(deadline_ms)
            .expect("ts")
            .to_rfc3339();
        self.instances.lock().await.insert(
            instance_id.to_owned(),
            MockInstance {
                instance_id: instance_id.to_owned(),
                status: "RUNNING".to_owned(),
                created_at,
                deadline,
                labels,
                behavior: MockRunBehavior::Hanging,
                destroyed: false,
            },
        );
    }

    async fn live_instance_ids(&self) -> Vec<String> {
        self.instances
            .lock()
            .await
            .values()
            .filter(|i| !i.destroyed)
            .map(|i| i.instance_id.clone())
            .collect()
    }

    async fn check_bearer(&self, headers: &HeaderMap) -> Result<(), (StatusCode, Json<Value>)> {
        let token = headers
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.strip_prefix("Bearer "))
            .unwrap_or_default();
        if self.valid_tokens.lock().await.iter().any(|t| t == token) {
            Ok(())
        } else {
            Err((
                StatusCode::UNAUTHORIZED,
                Json(json!({"code": "unauthenticated", "message": "invalid tenant token"})),
            ))
        }
    }
}

async fn start_mock_namespace(state: Arc<MockNamespaceState>) -> String {
    let app = Router::new()
        .route(
            "/namespace.cloud.iam.v1beta.TokenService/IssueTenantTokenWithOIDC",
            post(handle_issue_token),
        )
        .route(
            "/namespace.cloud.compute.v1beta.ComputeService/CreateInstance",
            post(handle_create_instance),
        )
        .route(
            "/namespace.cloud.compute.v1beta.ComputeService/WaitInstanceSync",
            post(handle_wait_instance),
        )
        .route(
            "/namespace.cloud.compute.v1beta.ComputeService/DescribeInstance",
            post(handle_describe_instance),
        )
        .route(
            "/namespace.cloud.compute.v1beta.ComputeService/ListInstances",
            post(handle_list_instances),
        )
        .route(
            "/namespace.cloud.compute.v1beta.ComputeService/DestroyInstance",
            post(handle_destroy_instance),
        )
        .route(
            "/namespace.cloud.compute.v1beta.CommandService/RunCommandSync",
            post(handle_run_command),
        )
        .with_state(state);

    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind mock ns");
    let url = format!("http://{}", listener.local_addr().expect("addr"));
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    url
}

/// Verifies the incoming self-issued OIDC JWT cryptographically against Tartan's live gateway
/// `/.well-known/openid-configuration` -> `/-/oidc/jwks.json` before issuing a tenant token.
async fn handle_issue_token(
    State(st): State<Arc<MockNamespaceState>>,
    Json(body): Json<Value>,
) -> (StatusCode, Json<Value>) {
    let jwt = body["oidc_token"].as_str().unwrap_or_default();
    let tenant_id = body["tenant_id"].as_str().unwrap_or_default();
    assert_eq!(tenant_id, TENANT_ID);

    let gateway = st
        .gateway_base
        .lock()
        .await
        .clone()
        .expect("gateway base set");

    // Fetch live OIDC discovery + JWKS from Tartan's unauthenticated gateway endpoints.
    let disc: Value = st
        .http
        .get(format!("{gateway}{CI_OIDC_DISCOVERY_PATH}"))
        .send()
        .await
        .expect("fetch discovery")
        .json()
        .await
        .expect("discovery json");
    assert_eq!(disc["issuer"], gateway);
    let jwks_uri = disc["jwks_uri"].as_str().expect("jwks_uri");
    assert!(jwks_uri.ends_with(CI_OIDC_JWKS_PATH));

    let jwks: Value = st
        .http
        .get(jwks_uri)
        .send()
        .await
        .expect("fetch jwks")
        .json()
        .await
        .expect("jwks json");
    let key = &jwks["keys"][0];
    assert!(
        key.get("d").is_none(),
        "private key must never appear in JWKS"
    );

    let x = URL_SAFE_NO_PAD
        .decode(key["x"].as_str().expect("x"))
        .expect("x b64");
    let y = URL_SAFE_NO_PAD
        .decode(key["y"].as_str().expect("y"))
        .expect("y b64");
    let mut uncompressed = Vec::with_capacity(65);
    uncompressed.push(0x04);
    uncompressed.extend_from_slice(&x);
    uncompressed.extend_from_slice(&y);
    let vk = VerifyingKey::from_sec1_bytes(&uncompressed).expect("verifying key");

    let mut parts = jwt.split('.');
    let h = parts.next().expect("h");
    let p = parts.next().expect("p");
    let s = parts.next().expect("s");
    let sig_bytes = URL_SAFE_NO_PAD.decode(s).expect("sig");
    let sig = Signature::from_slice(&sig_bytes).expect("sig slice");
    vk.verify(format!("{h}.{p}").as_bytes(), &sig)
        .expect("JWT signature verified via live Tartan JWKS");

    let claims: Value =
        serde_json::from_slice(&URL_SAFE_NO_PAD.decode(p).expect("claims")).expect("json");
    assert_eq!(claims["iss"], gateway);
    assert_eq!(claims["aud"], "federation.namespaceapis.com");
    assert_eq!(claims["sub"], "tartan:m3-e2e");

    let tok_n = st.next_tok.fetch_add(1, Ordering::SeqCst) + 1;
    let tenant_token = format!("ns_live_tenant_tok_{tok_n}");
    st.valid_tokens.lock().await.push(tenant_token.clone());
    st.iam_exchanges.fetch_add(1, Ordering::SeqCst);

    let exp_ms = st.clock.now_ms() + 300_000;
    let expires_at = DateTime::<Utc>::from_timestamp_millis(exp_ms)
        .expect("ts")
        .to_rfc3339();
    (
        StatusCode::OK,
        Json(json!({
            "tenant_token": tenant_token,
            "expires_at": expires_at,
        })),
    )
}

async fn handle_create_instance(
    State(st): State<Arc<MockNamespaceState>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> (StatusCode, Json<Value>) {
    if let Err(resp) = st.check_bearer(&headers).await {
        return resp;
    }
    st.create_payloads.lock().await.push(body.clone());

    let behavior = st
        .queued_behaviors
        .lock()
        .await
        .pop_front()
        .unwrap_or(MockRunBehavior::Pass);

    if matches!(behavior, MockRunBehavior::QuotaExceeded) {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            Json(json!({"code": "resource_exhausted", "message": "pilot quota reached"})),
        );
    }

    let id_n = st.next_id.fetch_add(1, Ordering::SeqCst) + 1;
    let instance_id = format!("ns-inst-{id_n}");
    let created_at = DateTime::<Utc>::from_timestamp_millis(st.clock.now_ms())
        .expect("ts")
        .to_rfc3339();
    let deadline = body["deadline"].as_str().unwrap_or(&created_at).to_owned();
    let labels = labels_from_wire(&body["labels"]);

    let ambiguous = matches!(behavior, MockRunBehavior::AmbiguousCreatePass);
    let stored_behavior = if ambiguous {
        MockRunBehavior::Pass
    } else {
        behavior
    };

    st.instances.lock().await.insert(
        instance_id.clone(),
        MockInstance {
            instance_id: instance_id.clone(),
            status: "RUNNING".to_owned(),
            created_at: created_at.clone(),
            deadline: deadline.clone(),
            labels: labels.clone(),
            behavior: stored_behavior,
            destroyed: false,
        },
    );

    if ambiguous {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(
                json!({"code": "unavailable", "message": "simulated ambiguous timeout after create"}),
            ),
        );
    }

    (
        StatusCode::OK,
        Json(json!({
            "metadata": {
                "instance_id": instance_id,
                "status": "RUNNING",
                "created_at": created_at,
                "deadline": deadline,
                "labels": labels_to_wire(&labels),
            }
        })),
    )
}

async fn handle_wait_instance(
    State(st): State<Arc<MockNamespaceState>>,
    headers: HeaderMap,
    Json(_body): Json<Value>,
) -> (StatusCode, Json<Value>) {
    if let Err(resp) = st.check_bearer(&headers).await {
        return resp;
    }
    (StatusCode::OK, Json(json!({})))
}

async fn handle_describe_instance(
    State(st): State<Arc<MockNamespaceState>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> (StatusCode, Json<Value>) {
    if let Err(resp) = st.check_bearer(&headers).await {
        return resp;
    }
    let id = body["instance_id"].as_str().unwrap_or_default();
    let guard = st.instances.lock().await;
    let Some(inst) = guard.get(id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({"code": "not_found", "message": "instance not found"})),
        );
    };
    let status = if inst.destroyed {
        "DESTROYED"
    } else {
        inst.status.as_str()
    };
    (
        StatusCode::OK,
        Json(json!({
            "metadata": {
                "instance_id": inst.instance_id,
                "status": status,
                "created_at": inst.created_at,
                "deadline": inst.deadline,
                "labels": labels_to_wire(&inst.labels),
            }
        })),
    )
}

async fn handle_list_instances(
    State(st): State<Arc<MockNamespaceState>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> (StatusCode, Json<Value>) {
    if let Err(resp) = st.check_bearer(&headers).await {
        return resp;
    }
    let filters: Vec<(String, String)> = body["label_filter"]
        .as_array()
        .expect("label_filter is a list of {name, value, op}")
        .iter()
        .map(|f| {
            assert_eq!(f["op"], "EQUAL", "only EQUAL filters are used");
            (
                f["name"].as_str().expect("name").to_owned(),
                f["value"].as_str().expect("value").to_owned(),
            )
        })
        .collect();
    let guard = st.instances.lock().await;
    let matching: Vec<Value> = guard
        .values()
        .filter(|inst| !inst.destroyed)
        .filter(|inst| filters.iter().all(|(k, v)| inst.labels.get(k) == Some(v)))
        .map(|inst| {
            json!({
                "instance_id": inst.instance_id,
                "status": inst.status,
                "created_at": inst.created_at,
                "deadline": inst.deadline,
                "labels": labels_to_wire(&inst.labels),
            })
        })
        .collect();
    (StatusCode::OK, Json(json!({ "instances": matching })))
}

async fn handle_destroy_instance(
    State(st): State<Arc<MockNamespaceState>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> (StatusCode, Json<Value>) {
    if let Err(resp) = st.check_bearer(&headers).await {
        return resp;
    }
    let id = body["instance_id"].as_str().unwrap_or_default();
    let mut guard = st.instances.lock().await;
    let Some(inst) = guard.get_mut(id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({"code": "not_found", "message": "already gone"})),
        );
    };
    if inst.destroyed {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({"code": "not_found", "message": "already destroyed"})),
        );
    }
    inst.destroyed = true;
    inst.status = "DESTROYED".to_owned();
    st.destroyed_ids.lock().await.push(id.to_owned());
    (StatusCode::OK, Json(json!({})))
}

async fn handle_run_command(
    State(st): State<Arc<MockNamespaceState>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> (StatusCode, Json<Value>) {
    if let Err(resp) = st.check_bearer(&headers).await {
        return resp;
    }
    let id = body["instance_id"].as_str().unwrap_or_default();
    let cmd: Vec<String> =
        serde_json::from_value(body["command"]["command"].clone()).expect("command.command");

    // Parse `--spec-b64` from the bootstrap invocation args so our mock builds exact matching reports.
    let spec: BootstrapLaunchSpec = cmd
        .windows(2)
        .find(|w| w[0] == "--spec-b64")
        .and_then(|w| STANDARD.decode(&w[1]).ok())
        .and_then(|raw| serde_json::from_slice(&raw).ok())
        .expect("bootstrap command carries valid --spec-b64");

    let behavior = {
        let guard = st.instances.lock().await;
        guard
            .get(id)
            .map(|i| i.behavior.clone())
            .unwrap_or(MockRunBehavior::Pass)
    };

    let started = (
        StatusCode::OK,
        Json(json!({
            "exit_code": 0,
            "stdout": STANDARD.encode("started\n"),
            "stderr": ""
        })),
    );
    assert!(
        cmd.iter().any(|a| a == "--detach"),
        "bootstrap must start detached"
    );
    if matches!(behavior, MockRunBehavior::Hanging) {
        // The runner starts but never pushes a result: the attempt stays running until
        // cancel/timeout/drain.
        return started;
    }
    let result_url = cmd
        .windows(2)
        .find(|w| w[0] == "--result-url")
        .map(|w| w[1].clone())
        .expect("bootstrap command carries --result-url");
    let result_token = body["command"]["env_vars"]
        .as_array()
        .and_then(|vars| vars.iter().find(|var| var["name"] == RESULT_TOKEN_ENV_VAR))
        .and_then(|var| var["value"].as_str())
        .expect("result token in command.env_vars")
        .to_owned();

    let envelope = match behavior {
        MockRunBehavior::Pass | MockRunBehavior::AmbiguousCreatePass => {
            let report = serde_json::to_vec(&json!({
                "schema_version": "1",
                "project_name": "tartan",
                "pipeline": spec.pipeline_name,
                "selection": "executed",
                "status": "success",
                "context": {
                    "sha": spec.head_sha,
                    "base_sha": spec.base_sha,
                    "metadata": {
                        "run_id": spec.run_id,
                        "attempt_id": spec.attempt_id,
                    }
                },
                "tasks": [{"name": "docs", "status": "success", "duration_ms": 110}]
            }))
            .expect("json");
            BootstrapEnvelope {
                exit_code: 0,
                signal: None,
                report_bytes_b64: Some(STANDARD.encode(report)),
                report_error: None,
                report_oversized: false,
                head_sha_verified: true,
                base_sha_resolved: spec.base_sha.is_some(),
                elapsed_ms: 150,
                log_tail: Some("docs passed".to_owned()),
                timed_out: false,
            }
        }
        MockRunBehavior::PassedNoWork => {
            let report = serde_json::to_vec(&json!({
                "schema_version": "1",
                "project_name": "tartan",
                "pipeline": spec.pipeline_name,
                "selection": "no_affected_tasks",
                "status": "success",
                "context": {
                    "sha": spec.head_sha,
                    "base_sha": spec.base_sha,
                    "metadata": {
                        "run_id": spec.run_id,
                        "attempt_id": spec.attempt_id,
                    }
                },
                "tasks": []
            }))
            .expect("json");
            BootstrapEnvelope {
                exit_code: 0,
                signal: None,
                report_bytes_b64: Some(STANDARD.encode(report)),
                report_error: None,
                report_oversized: false,
                head_sha_verified: true,
                base_sha_resolved: true,
                elapsed_ms: 80,
                log_tail: Some("no affected tasks".to_owned()),
                timed_out: false,
            }
        }
        MockRunBehavior::OversizedReport => BootstrapEnvelope {
            exit_code: 0,
            signal: None,
            report_bytes_b64: None,
            report_error: Some(format!("report exceeded {MAX_REPORT_BYTES} byte limit")),
            report_oversized: true,
            head_sha_verified: true,
            base_sha_resolved: true,
            elapsed_ms: 90,
            log_tail: None,
            timed_out: false,
        },
        MockRunBehavior::CorruptReport => BootstrapEnvelope {
            exit_code: 0,
            signal: None,
            report_bytes_b64: Some(STANDARD.encode(b"{corrupt json!!!")),
            report_error: None,
            report_oversized: false,
            head_sha_verified: true,
            base_sha_resolved: true,
            elapsed_ms: 90,
            log_tail: None,
            timed_out: false,
        },
        MockRunBehavior::TamperedShaReport => {
            let report = serde_json::to_vec(&json!({
                "schema_version": "1",
                "project_name": "tartan",
                "pipeline": spec.pipeline_name,
                "selection": "executed",
                "status": "success",
                "context": {
                    "sha": SHA_C,
                    "base_sha": spec.base_sha,
                    "metadata": {
                        "run_id": spec.run_id,
                        "attempt_id": spec.attempt_id,
                    }
                },
                "tasks": [{"name": "docs", "status": "success", "duration_ms": 10}]
            }))
            .expect("json");
            BootstrapEnvelope {
                exit_code: 0,
                signal: None,
                report_bytes_b64: Some(STANDARD.encode(report)),
                report_error: None,
                report_oversized: false,
                head_sha_verified: true,
                base_sha_resolved: true,
                elapsed_ms: 90,
                log_tail: None,
                timed_out: false,
            }
        }
        MockRunBehavior::Hanging | MockRunBehavior::QuotaExceeded => unreachable!(),
    };

    // Like the detached bootstrap, stream cuenv's events while the attempt runs, then push the
    // result to the forge, after the start call returns.
    let events_url = result_url.replace("/result", "/events");
    let streams = matches!(behavior, MockRunBehavior::Pass);
    let http = st.http.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(50)).await;
        if streams {
            let batch = json!({
                "seq": 1,
                "events": [
                    {"category": {"type": "Ci", "data": {"event": "PipelinePlanned", "data": {
                        "project": "projects/tartan", "pipeline": "default",
                        "tasks": [{"name": "docs", "selected": true}]}}}},
                    {"category": {"type": "Task", "data": {"event": "Output", "data": {
                        "name": "docs", "stream": "Stdout", "content": "built"}}}},
                ],
            });
            let post = |token: String| {
                http.post(&events_url)
                    .bearer_auth(token)
                    .json(&batch)
                    .send()
            };
            let wrong = post("wrong".to_owned()).await.expect("post events");
            assert_eq!(wrong.status(), reqwest::StatusCode::UNAUTHORIZED);
            for _ in 0..2 {
                // The second send repeats batch 1: accepted, not published again.
                let response = post(result_token.clone()).await.expect("post events");
                assert_eq!(response.status(), reqwest::StatusCode::NO_CONTENT);
            }
        }
        let body = tartan_attempt_bootstrap::pushable_result(&envelope).expect("json");
        let response = http
            .post(&result_url)
            .bearer_auth(&result_token)
            .header("content-type", "application/json")
            .body(body)
            .send()
            .await
            .expect("push result to forge");
        assert_eq!(
            response.status(),
            reqwest::StatusCode::NO_CONTENT,
            "forge must record the runner's pushed result"
        );
    });
    started
}

fn write_self_issuer_key(dir: &TempDir) -> std::path::PathBuf {
    let secret = p256::SecretKey::from_slice(&[9_u8; 32]).expect("scalar");
    let point = p256::EncodedPoint::from(secret.public_key());
    let jwks = json!({
        "keys": [{
            "kty": "EC",
            "crv": "P-256",
            "alg": "ES256",
            "use": "sig",
            "kid": "m3-gateway-k1",
            "x": URL_SAFE_NO_PAD.encode(point.x().expect("x")),
            "y": URL_SAFE_NO_PAD.encode(point.y().expect("y")),
            "d": URL_SAFE_NO_PAD.encode(secret.to_bytes()),
        }]
    });
    let path = dir.path().join("ci-self-issuer.jwks.json");
    std::fs::write(&path, serde_json::to_vec(&jwks).expect("json")).expect("write");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).expect("chmod");
    path
}

struct E2eHarness {
    http: reqwest::Client,
    base: String,
    repo_path: String,
    repo_id: String,
    owner_token: String,
    client: rivetkit::client::Client,
}

impl E2eHarness {
    async fn wait_for_run_state(&self, run_id: &str, expected_states: &[&str]) -> CiRunDetail {
        for _ in 0..80 {
            let _ = ci_ledger_handle(&self.client, &self.repo_id, None)
                .expect("handle")
                .send(ReconcileCi {
                    sync_repo_events: false,
                })
                .await;
            let detail: CiRunDetail = self
                .http
                .get(format!(
                    "{}/-/api/tree/{}/-/ci/runs/{run_id}",
                    self.base, self.repo_path
                ))
                .bearer_auth(&self.owner_token)
                .send()
                .await
                .expect("get run")
                .json()
                .await
                .expect("json");
            if expected_states.contains(&detail.run.state.as_str()) {
                return detail;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        let detail: CiRunDetail = self
            .http
            .get(format!(
                "{}/-/api/tree/{}/-/ci/runs/{run_id}",
                self.base, self.repo_path
            ))
            .bearer_auth(&self.owner_token)
            .send()
            .await
            .expect("get run")
            .json()
            .await
            .expect("json");
        panic!(
            "run {run_id} did not reach {:?}; stuck at state={} detail={detail:?}",
            expected_states, detail.run.state
        );
    }
}

#[tokio::test]
async fn namespace_adapter_full_offline_e2e_lifecycle() {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("after 1970")
        .as_nanos();
    let forge_id = format!("{FORGE_ID}-{nanos}");
    let tmp = TempDir::new().expect("tempdir");
    let clock = Arc::new(common::TestClock::default());
    let ns_state = MockNamespaceState::new(forge_id.clone(), clock.clone());
    let ns_url = start_mock_namespace(ns_state.clone()).await;

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind gw");
    let base = format!("http://{}", listener.local_addr().expect("addr"));
    *ns_state.gateway_base.lock().await = Some(base.clone());

    let key_path = write_self_issuer_key(&tmp);
    let ci_config = CiDeploymentConfig {
        max_concurrent: 2,
        default_deadline_secs: 900,
        allowed_repos: vec!["*".to_owned()],
        runner_image: Some(RUNNER_IMAGE.to_owned()),
        cuenv_pin: Some("0.91.0".to_owned()),
        backend: CiBackendConfig::Namespace(Box::new(NamespaceBackendConfig {
            runner: Default::default(),
            region_endpoint: ns_url.clone(),
            iam_endpoint: ns_url.clone(),
            tenant_id: TENANT_ID.to_owned(),
            egress_allowlist: vec!["code.rawkode.academy:443".to_owned()],
            auth: NamespaceAuthConfig::Oidc {
                audience: "federation.namespaceapis.com".to_owned(),
                provider: OidcTokenProviderConfig::SelfIssuer {
                    issuer: base.clone(),
                    subject: "tartan:m3-e2e".to_owned(),
                    key_file_env: "TARTAN_CI_OIDC_KEY_FILE".to_owned(),
                    ttl_secs: 300,
                },
            },
        })),
    };

    let key_path_str = key_path.display().to_string();
    let ci_runtime = build_ci_runtime(
        &forge_id,
        &base,
        Some(&ci_config),
        &|k| (k == "TARTAN_CI_OIDC_KEY_FILE").then(|| key_path_str.clone()),
        clock.clone(),
    )
    .expect("build ci runtime");
    assert!(ci_runtime.runner.availability().is_enabled());
    assert_eq!(ci_runtime.runner.name(), "namespace");
    assert!(ci_runtime.self_issuer_public.is_some());

    let identity = common::IdentityWorld::start().await;
    let store: Arc<dyn object_store::ObjectStore> = Arc::new(object_store::memory::InMemory::new());
    let extensions = Arc::new(Extensions::new(
        tartan_extensions::ExtensionRuntime::new().expect("wasm"),
        store.clone(),
    ));
    extensions.set_available([]);

    install_services(Services {
        inventory_repository: None,
        forge_id,
        git_host: Arc::new(NoopGitHost),
        public_url: base.clone(),
        extensions,
        clock: clock.clone(),
        owners: identity.owners(),
        readers: Readers::default(),
        participants: Readers::default(),
        resolver: identity.resolver.clone(),
        identity_limits: tartan_forge::IdentityLimits::default(),
        objects: store.clone(),
        state_dir: tmp.path().join("state"),
        branch_updater: Arc::new(tartan_forge::NoBranchUpdates),
        remotes: Arc::new(tartan_forge::NoRemotes),
        ci_runner: ci_runtime.runner.clone(),
        ci_config: Some(ci_config.clone()),
    })
    .expect("install services");

    let mut registry = Registry::new();
    register_actors(&mut registry);
    let actors = common::Actors::start(registry, "m3ns").await;
    let client = actors.client().clone();

    let state = GatewayState {
        client: client.clone(),
        access: identity.access(&base, Readers::default(), clock.clone()),
        webhook_secret: Arc::from(WEBHOOK_SECRET),
        files: tartan::extension_files::ExtensionFiles::new(store.clone()),
        registry: RegistryStore::new(store.clone()),
        tree: Arc::default(),
        web_dir: None,
        imports: Default::default(),
        ci_self_issuer: ci_runtime.self_issuer_public.clone(),
        ci_job_signer: ci_runtime.job_signer.clone(),
        refused_crawlers: std::sync::Arc::default(),
    };
    common::serve(listener, router(state));

    let http = reqwest::Client::new();

    // 1. Verify public unauthenticated OIDC discovery & JWKS routes AND zero route conflict.
    let disc_resp = http
        .get(format!("{base}{CI_OIDC_DISCOVERY_PATH}"))
        .send()
        .await
        .expect("discovery");
    assert_eq!(disc_resp.status(), StatusCode::OK);
    let disc_json: Value = disc_resp.json().await.expect("json");
    assert_eq!(disc_json["issuer"], base);
    assert_eq!(disc_json["jwks_uri"], format!("{base}{CI_OIDC_JWKS_PATH}"));

    let jwks_resp = http
        .get(format!("{base}{CI_OIDC_JWKS_PATH}"))
        .send()
        .await
        .expect("jwks");
    assert_eq!(jwks_resp.status(), StatusCode::OK);
    let jwks_json: Value = jwks_resp.json().await.expect("json");
    assert_eq!(jwks_json["keys"][0]["kid"], "m3-gateway-k1");
    assert!(jwks_json["keys"][0].get("d").is_none());

    // Existing `/-/auth/jwks.json` stays completely separate and working.
    let auth_jwks_resp = http
        .get(format!("{base}/-/auth/jwks.json"))
        .send()
        .await
        .expect("auth jwks");
    assert_eq!(auth_jwks_resp.status(), StatusCode::OK);
    let auth_jwks: Value = auth_jwks_resp.json().await.expect("json");
    assert_ne!(auth_jwks["keys"][0]["kid"], "m3-gateway-k1");

    // Create owner token and test repository.
    let owner_token = common::admin_token(
        &client,
        &identity.owner,
        vec![TokenScope::Read, TokenScope::Write, TokenScope::Admin],
    )
    .await;

    let g = http
        .post(format!("{base}/-/api/tree"))
        .bearer_auth(&owner_token)
        .json(&json!({"kind": "group", "slug": "rawkode"}))
        .send()
        .await
        .expect("create group");
    assert!(g.status().is_success());
    let r = http
        .post(format!("{base}/-/api/tree/rawkode"))
        .bearer_auth(&owner_token)
        .json(&json!({"kind": "repo", "slug": "academy"}))
        .send()
        .await
        .expect("create repo");
    assert!(r.status().is_success());
    let repo_node: Value = r.json().await.expect("repo json");
    let repo_id = repo_node["id"].as_str().expect("repo id").to_owned();
    let repo_path = "rawkode/academy";
    let harness = E2eHarness {
        http: http.clone(),
        base: base.clone(),
        repo_path: repo_path.to_owned(),
        repo_id: repo_id.clone(),
        owner_token: owner_token.clone(),
        client: client.clone(),
    };

    // Helper closure to dispatch a manual run.
    let dispatch = |key: &str, head: &str, base_sha: &str, deadline_secs: Option<u64>| {
        let http = http.clone();
        let base = base.clone();
        let owner_token = owner_token.clone();
        let key = key.to_owned();
        let head = head.to_owned();
        let base_sha = base_sha.to_owned();
        async move {
            let mut body = json!({
                "project": "tartan",
                "project_root": "projects/tartan",
                "pipeline": "default",
                "ref_name": "refs/heads/main",
                "head_sha": head,
                "base_sha": base_sha,
                "idempotency_key": key,
            });
            if let Some(d) = deadline_secs {
                body["deadline_secs"] = json!(d);
            }
            let resp = http
                .post(format!("{base}/-/api/tree/{repo_path}/-/ci/dispatch"))
                .bearer_auth(&owner_token)
                .json(&body)
                .send()
                .await
                .expect("dispatch");
            assert_eq!(resp.status(), StatusCode::CREATED);
            resp.json::<CiRunDetail>().await.expect("run detail")
        }
    };

    // 2. Normal pass (proves live self_issuer OIDC JWT verified via gateway JWKS -> IAM -> Compute!).
    ns_state.push_behavior(MockRunBehavior::Pass).await;
    let run1 = dispatch("k-pass", SHA_A, SHA_B, None).await;
    let done1 = harness
        .wait_for_run_state(&run1.run.run_id, &["passed"])
        .await;
    assert_eq!(done1.run.state, "passed");
    assert!(done1.attempts[0].report_object_key.is_some());
    assert!(ns_state.iam_exchanges.load(Ordering::SeqCst) >= 1);
    assert!(ns_state.live_instance_ids().await.is_empty());

    // The events the runner streamed were published once, as `ci.attempt.events`.
    let streamed: Vec<Value> = ci_ledger_handle(&client, &harness.repo_id, None)
        .expect("handle")
        .send(ReadEvents {
            after: 0,
            limit: 500,
        })
        .await
        .expect("ledger events")
        .into_iter()
        .filter(|e| e.kind == "ci.attempt.events" && e.data["run_id"] == done1.run.run_id)
        .map(|e| e.data)
        .collect();
    assert_eq!(streamed.len(), 1, "{streamed:?}");
    assert_eq!(streamed[0]["seq"], 1);
    assert_eq!(streamed[0]["attempt_id"], done1.attempts[0].attempt_id);
    assert_eq!(streamed[0]["events"].as_array().map(Vec::len), Some(2));

    // Verify GetCiRun JSON never exposes lease_token and CreateInstance tags tartan.pool.
    let raw_run: Value = http
        .get(format!(
            "{base}/-/api/tree/{repo_path}/-/ci/runs/{}",
            run1.run.run_id
        ))
        .bearer_auth(&owner_token)
        .send()
        .await
        .expect("get raw run")
        .json()
        .await
        .expect("raw run json");
    assert!(
        raw_run["attempts"][0].get("lease_token").is_none(),
        "GetCiRun must never expose lease_token"
    );
    let first_create = ns_state.create_payloads.lock().await[0].clone();
    let first_labels = labels_from_wire(&first_create["labels"]);
    let expected_pool = first_labels
        .get(tartan_runner_namespace::LABEL_POOL)
        .expect("CreateInstance must propagate the CiLedger actor's pool label")
        .clone();
    assert!(
        expected_pool.starts_with("m3ns-"),
        "expected non-default pool starting with m3ns-, got {expected_pool:?}"
    );

    // 3. Zero-work (`passed_no_work`).
    ns_state.push_behavior(MockRunBehavior::PassedNoWork).await;
    let run2 = dispatch("k-nowork", SHA_A, SHA_B, None).await;
    let done2 = harness
        .wait_for_run_state(&run2.run.run_id, &["passed_no_work"])
        .await;
    assert_eq!(done2.run.state, "passed_no_work");
    assert!(ns_state.live_instance_ids().await.is_empty());

    // 4. Ambiguous CreateInstance (server creates VM then returns HTTP 503) -> find_by_attempt recovery!
    ns_state
        .push_behavior(MockRunBehavior::AmbiguousCreatePass)
        .await;
    let run3 = dispatch("k-ambiguous", SHA_A, SHA_B, None).await;
    let done3 = harness
        .wait_for_run_state(&run3.run.run_id, &["passed"])
        .await;
    assert_eq!(done3.run.state, "passed");
    assert!(ns_state.live_instance_ids().await.is_empty());

    // 5. Namespace has no machine -> the run waits in the queue, then passes.
    ns_state.push_behavior(MockRunBehavior::QuotaExceeded).await;
    let run4 = dispatch("k-quota", SHA_A, SHA_B, None).await;
    let waiting = harness
        .wait_for_run_state(&run4.run.run_id, &["queued"])
        .await;
    assert!(
        waiting.attempts[0]
            .summary
            .as_deref()
            .is_some_and(|summary| summary.contains("pilot quota reached"))
    );
    assert!(ns_state.live_instance_ids().await.is_empty());
    clock.advance(Duration::from_secs(31));
    harness
        .wait_for_run_state(&run4.run.run_id, &["passed"])
        .await;
    assert!(ns_state.live_instance_ids().await.is_empty());

    // 6. Oversized, corrupt, and tampered-SHA report rejection -> all `report_invalid`!
    for (idx, behavior) in [
        MockRunBehavior::OversizedReport,
        MockRunBehavior::CorruptReport,
        MockRunBehavior::TamperedShaReport,
    ]
    .into_iter()
    .enumerate()
    {
        ns_state.push_behavior(behavior).await;
        let run = dispatch(&format!("k-bad-{idx}"), SHA_A, SHA_B, None).await;
        let done = harness
            .wait_for_run_state(&run.run.run_id, &["report_invalid"])
            .await;
        assert_eq!(done.run.state, "report_invalid");
        assert!(ns_state.live_instance_ids().await.is_empty());
    }

    // 7. Cancel running attempt -> `cancelled` + destroyed.
    ns_state.push_behavior(MockRunBehavior::Hanging).await;
    let run_cancel = dispatch("k-cancel", SHA_A, SHA_B, None).await;
    harness
        .wait_for_run_state(&run_cancel.run.run_id, &["running"])
        .await;
    let cancel_resp = http
        .post(format!(
            "{base}/-/api/tree/{repo_path}/-/ci/runs/{}/cancel",
            run_cancel.run.run_id
        ))
        .bearer_auth(&owner_token)
        .json(&json!({"reason": "operator cancelled"}))
        .send()
        .await
        .expect("cancel");
    assert_eq!(cancel_resp.status(), StatusCode::OK);
    let done_cancel = harness
        .wait_for_run_state(&run_cancel.run.run_id, &["cancelled"])
        .await;
    assert_eq!(done_cancel.run.state, "cancelled");
    assert!(ns_state.live_instance_ids().await.is_empty());

    // 8. Deadline timeout -> `timed_out` + destroyed.
    ns_state.push_behavior(MockRunBehavior::Hanging).await;
    let run_to = dispatch("k-timeout", SHA_A, SHA_B, Some(60)).await;
    harness
        .wait_for_run_state(&run_to.run.run_id, &["running"])
        .await;
    clock.advance(Duration::from_secs(65));
    let done_to = harness
        .wait_for_run_state(&run_to.run.run_id, &["timed_out"])
        .await;
    assert_eq!(done_to.run.state, "timed_out");
    assert!(ns_state.live_instance_ids().await.is_empty());

    // 9. Orphan sweeper: start 1 genuinely active attempt + inject 3 orphans (unknown, terminal, expired).
    ns_state.push_behavior(MockRunBehavior::Hanging).await;
    let run_live = dispatch("k-live-orphan-test", SHA_A, SHA_B, Some(900)).await;
    let live_detail = harness
        .wait_for_run_state(&run_live.run.run_id, &["running"])
        .await;
    let live_instance_id = live_detail.attempts[0]
        .instance_id
        .clone()
        .expect("live instance_id");

    let now_ms = clock.now_ms();
    ns_state
        .inject_leaked_instance(
            "orphan-unknown",
            &repo_id,
            "run_does_not_exist",
            "att_unknown",
            now_ms + 600_000,
        )
        .await;
    ns_state
        .inject_leaked_instance(
            "orphan-terminal",
            &repo_id,
            &done1.run.run_id,
            &done1.attempts[0].attempt_id,
            now_ms + 600_000,
        )
        .await;
    ns_state
        .inject_leaked_instance(
            "orphan-expired",
            &repo_id,
            &run_live.run.run_id,
            &live_detail.attempts[0].attempt_id,
            now_ms - 1_000,
        )
        .await;
    ns_state
        .inject_leaked_instance(
            "orphan-mismatched-instance",
            &repo_id,
            &run_live.run.run_id,
            &live_detail.attempts[0].attempt_id,
            now_ms + 600_000,
        )
        .await;

    let live_before_sweep = ci_runtime
        .runner
        .list_managed()
        .await
        .expect("list managed before sweep");
    let live_handle = live_before_sweep
        .iter()
        .find(|h| h.instance_id == live_instance_id)
        .expect("live instance handle");
    assert_eq!(
        live_handle.pool.as_deref(),
        Some(expected_pool.as_str()),
        "InstanceHandle must carry the non-default pool label for the orphan sweeper"
    );

    let sweep = sweep_orphans_once(
        ci_runtime.runner.as_ref(),
        &client,
        clock.as_ref(),
        ci_runtime.default_deadline_secs,
    )
    .await
    .expect("orphan sweep");
    assert_eq!(sweep.scanned, 5);
    assert_eq!(sweep.reaped.len(), 4);
    let reaped_ids: Vec<&str> = sweep
        .reaped
        .iter()
        .map(|r| r.instance_id.as_str())
        .collect();
    assert!(reaped_ids.contains(&"orphan-unknown"));
    assert!(reaped_ids.contains(&"orphan-terminal"));
    assert!(reaped_ids.contains(&"orphan-expired"));
    assert!(reaped_ids.contains(&"orphan-mismatched-instance"));
    assert_eq!(ns_state.live_instance_ids().await, vec![live_instance_id]);

    // 10. Stop/drain failback drill -> cancels live attempt, active_slots == 0, 0 managed instances!
    let drain_resp = http
        .put(format!("{base}/-/api/ci/admissions"))
        .bearer_auth(&owner_token)
        .json(&json!({
            "admissions_enabled": false,
            "drain_cancel_inflight": true
        }))
        .send()
        .await
        .expect("drain");
    assert_eq!(drain_resp.status(), StatusCode::OK);

    let drained = harness
        .wait_for_run_state(&run_live.run.run_id, &["cancelled"])
        .await;
    assert_eq!(drained.run.state, "cancelled");

    let admissions: CiAdmissionsStatus = ci_control_handle(&client)
        .expect("ctrl")
        .send(tartan_forge::GetCiAdmissions {})
        .await
        .expect("status");
    assert!(!admissions.admissions_enabled);
    assert_eq!(admissions.active_slots, 0);

    let remaining = ci_runtime
        .runner
        .list_managed()
        .await
        .expect("list_managed");
    assert!(
        remaining.is_empty(),
        "expected 0 managed instances after drain, found {remaining:?}"
    );
    assert!(ns_state.live_instance_ids().await.is_empty());

    // Sanity-check advisory checks endpoint still works and reports advisory=true.
    let checks: Vec<CiCheckView> = http
        .get(format!("{base}/-/api/tree/{repo_path}/-/ci/checks"))
        .bearer_auth(&owner_token)
        .send()
        .await
        .expect("checks")
        .json()
        .await
        .expect("checks json");
    assert!(checks.iter().all(|c| c.advisory));

    actors.shutdown().await;
}

/// Namespace sends labels as a list of `{name, value}` messages, never a map.
fn labels_from_wire(v: &Value) -> BTreeMap<String, String> {
    v.as_array()
        .expect("labels are a list of {name, value}")
        .iter()
        .map(|l| {
            (
                l["name"].as_str().expect("label name").to_owned(),
                l["value"].as_str().expect("label value").to_owned(),
            )
        })
        .collect()
}

fn labels_to_wire(labels: &BTreeMap<String, String>) -> Value {
    Value::Array(
        labels
            .iter()
            .map(|(name, value)| json!({"name": name, "value": value}))
            .collect(),
    )
}
