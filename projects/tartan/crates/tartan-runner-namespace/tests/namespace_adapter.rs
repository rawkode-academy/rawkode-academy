//! Offline integration tests for `tartan-runner-namespace`:
//! - All 5 pluggable workload auth providers (`fly` UDS, `file`, `http`, `self_issuer`, `static_token`)
//! - Token caching, proactive expiry refresh, and HTTP 401 retry-once re-exchange
//! - Redacted `Debug` output (no leaked OIDC/tenant tokens)
//! - Namespace Compute Connect/JSON wire contract (shape, RFC3339 deadline, 5 labels, BLOCK egress
//!   with explicit ALLOW rules, digest-pinned image, empty volumes, empty env)
//! - Ambiguous create -> `find_by_attempt`, idempotent `reap`, error classification.

#![allow(clippy::unwrap_used)]

use std::os::unix::fs::PermissionsExt as _;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering};

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::routing::post;
use axum::{Json, Router};
use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use p256::ecdsa::signature::Verifier as _;
use p256::ecdsa::{Signature, VerifyingKey};
use serde_json::{Value, json};
use tartan_attempt_bootstrap::{
    BootstrapEnvelope, IDENTITY_SECRET_ENV_VAR, INPUTS_ENV_VAR, REGISTRY_GRANT_ENV_VAR,
    RESULT_TOKEN_ENV_VAR,
};
use tartan_config::deployment::{
    NamespaceAuthConfig, NamespaceBackendConfig, OidcHttpMethod, OidcTokenProviderConfig,
    RunnerPlacement,
};
use tartan_forge::Clock;
use tartan_forge::ci::{BackendError, CreateInstanceRequest, InstancePhase, RunnerBackend};
use tartan_forge::oidc_source::{SelfIssuerOidcSource, WorkloadAuth};
use tartan_runner_namespace::{
    LABEL_ATTEMPT_ID, LABEL_FORGE_ID, LABEL_MANAGED, LABEL_POOL, LABEL_REPO_ID, LABEL_RUN_ID,
    NamespaceAuth, NamespaceBackendOptions, NamespaceRunnerBackend,
};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, UnixListener};
use tokio::sync::Mutex;

const SHA_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const SHA_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const PINNED_IMAGE: &str = "nscr.io/dbjdlqg1sjeoq/tartan-ci-pilot@sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

#[derive(Debug)]
struct FakeClock(AtomicI64);

impl FakeClock {
    fn new(ms: i64) -> Self {
        Self(AtomicI64::new(ms))
    }

    fn advance_ms(&self, delta: i64) {
        self.0.fetch_add(delta, Ordering::SeqCst);
    }
}

impl Clock for FakeClock {
    fn now_ms(&self) -> i64 {
        self.0.load(Ordering::SeqCst)
    }
}

/// Value of a label in Namespace's `[{name, value}]` label list.
fn label<'a>(labels: &'a Value, name: &str) -> Option<&'a str> {
    labels
        .as_array()?
        .iter()
        .find(|l| l["name"] == name)
        .and_then(|l| l["value"].as_str())
}

fn make_jwt(sub: &str, aud: &str, exp_secs: i64) -> String {
    let h = URL_SAFE_NO_PAD.encode(br#"{"alg":"ES256","typ":"JWT"}"#);
    let p = URL_SAFE_NO_PAD.encode(
        json!({"iss": "https://issuer.test", "sub": sub, "aud": aud, "exp": exp_secs}).to_string(),
    );
    format!("{h}.{p}.sig")
}

fn make_es256_jwks_file(dir: &TempDir) -> (std::path::PathBuf, VerifyingKey) {
    let secret = p256::SecretKey::from_slice(&[7_u8; 32]).expect("valid scalar");
    let point = p256::EncodedPoint::from(secret.public_key());
    let jwks = json!({
        "keys": [{
            "kty": "EC",
            "crv": "P-256",
            "alg": "ES256",
            "use": "sig",
            "kid": "k-ns-1",
            "x": URL_SAFE_NO_PAD.encode(point.x().expect("x")),
            "y": URL_SAFE_NO_PAD.encode(point.y().expect("y")),
            "d": URL_SAFE_NO_PAD.encode(secret.to_bytes()),
        }]
    });
    let path = dir.path().join("self-issuer.jwks.json");
    std::fs::write(&path, serde_json::to_vec(&jwks).expect("json")).expect("write");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).expect("chmod");
    (path, VerifyingKey::from(&secret.public_key()))
}

struct MockIamState {
    exchanges: AtomicUsize,
    clock: Arc<FakeClock>,
    ttl_secs: i64,
    seen_tokens: Mutex<Vec<(String, String)>>,
    verify_key: Option<VerifyingKey>,
}

async fn start_mock_iam(
    clock: Arc<FakeClock>,
    ttl_secs: i64,
    verify_key: Option<VerifyingKey>,
) -> (String, Arc<MockIamState>) {
    let state = Arc::new(MockIamState {
        exchanges: AtomicUsize::new(0),
        clock,
        ttl_secs,
        seen_tokens: Mutex::new(Vec::new()),
        verify_key,
    });
    let app = Router::new()
        .route(
            "/namespace.cloud.iam.v1beta.TokenService/IssueTenantTokenWithOIDC",
            post(
                |State(st): State<Arc<MockIamState>>, Json(body): Json<Value>| async move {
                    let oidc_token = body["oidc_token"].as_str().unwrap_or_default().to_owned();
                    let tenant_id = body["tenant_id"].as_str().unwrap_or_default().to_owned();
                    if let Some(vk) = &st.verify_key {
                        let mut parts = oidc_token.split('.');
                        let h = parts.next().unwrap_or_default();
                        let p = parts.next().unwrap_or_default();
                        let s = parts.next().unwrap_or_default();
                        let sig_bytes = URL_SAFE_NO_PAD.decode(s).expect("sig b64");
                        let sig = Signature::from_slice(&sig_bytes).expect("es256 sig");
                        vk.verify(format!("{h}.{p}").as_bytes(), &sig)
                            .expect("ES256 signature must verify");
                    }
                    let count = st.exchanges.fetch_add(1, Ordering::SeqCst) + 1;
                    st.seen_tokens
                        .lock()
                        .await
                        .push((tenant_id.clone(), oidc_token));
                    let exp_ms = st.clock.now_ms() + st.ttl_secs * 1000;
                    let expires_at = chrono::DateTime::<chrono::Utc>::from_timestamp_millis(exp_ms)
                        .expect("ts")
                        .to_rfc3339();
                    (
                        StatusCode::OK,
                        Json(json!({
                            "tenant_token": format!("ns_tenant_tok_{count}"),
                            "expires_at": expires_at,
                        })),
                    )
                },
            ),
        )
        .with_state(state.clone());

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (format!("http://{addr}"), state)
}

#[tokio::test]
async fn all_pluggable_oidc_providers_and_static_token_exchange_and_redact_debug() {
    let tmp = TempDir::new().expect("tempdir");
    let clock = Arc::new(FakeClock::new(1_760_000_000_000));
    let (iam_url, iam_state) = start_mock_iam(clock.clone(), 300, None).await;

    // 1. Fly UDS provider
    let sock_path = tmp.path().join("fly.sock");
    let uds = UnixListener::bind(&sock_path).expect("bind uds");
    let fly_jwt = make_jwt("fly-app", "federation.namespaceapis.com", 1_760_000_600);
    let fly_jwt_srv = fly_jwt.clone();
    tokio::spawn(async move {
        if let Ok((mut stream, _)) = uds.accept().await {
            let mut buf = [0_u8; 2048];
            let _ = stream.read(&mut buf).await;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                fly_jwt_srv.len(),
                fly_jwt_srv
            );
            let _ = stream.write_all(resp.as_bytes()).await;
        }
    });
    let fly_auth = WorkloadAuth::from_config(
        &NamespaceAuthConfig::Oidc {
            audience: "federation.namespaceapis.com".to_owned(),
            provider: OidcTokenProviderConfig::Fly {
                socket: sock_path.display().to_string(),
            },
        },
        &|_| None,
        clock.clone(),
    )
    .expect("fly auth");
    let ns_fly = NamespaceAuth::new(&iam_url, "tenant_fly", fly_auth, clock.clone()).expect("ns");
    assert_eq!(ns_fly.bearer_token().await.expect("tok"), "ns_tenant_tok_1");
    let dbg = format!("{ns_fly:?}");
    assert!(
        !dbg.contains("ns_tenant_tok_1"),
        "token leaked in Debug: {dbg}"
    );
    assert!(!dbg.contains(&fly_jwt), "oidc jwt leaked in Debug: {dbg}");

    // 2. File provider
    let token_file = tmp.path().join("k8s-oidc.jwt");
    let file_jwt = make_jwt("k8s-sa", "federation.namespaceapis.com", 1_760_000_600);
    std::fs::write(&token_file, &file_jwt).expect("write");
    let file_auth = WorkloadAuth::from_config(
        &NamespaceAuthConfig::Oidc {
            audience: "federation.namespaceapis.com".to_owned(),
            provider: OidcTokenProviderConfig::File {
                path: token_file.display().to_string(),
            },
        },
        &|_| None,
        clock.clone(),
    )
    .expect("file auth");
    let ns_file =
        NamespaceAuth::new(&iam_url, "tenant_file", file_auth, clock.clone()).expect("ns");
    assert_eq!(
        ns_file.bearer_token().await.expect("tok"),
        "ns_tenant_tok_2"
    );

    // 3. HTTP provider (POST with audience_field + response_field + auth_env)
    let http_jwt = make_jwt("http-wl", "federation.namespaceapis.com", 1_760_000_600);
    let http_jwt_srv = http_jwt.clone();
    let http_app = Router::new().route(
        "/token",
        post(move |headers: HeaderMap, Json(body): Json<Value>| {
            let jwt = http_jwt_srv.clone();
            async move {
                assert_eq!(
                    headers.get("authorization").and_then(|v| v.to_str().ok()),
                    Some("Bearer meta-secret")
                );
                assert_eq!(body["aud"], "federation.namespaceapis.com");
                Json(json!({ "data": { "id_token": jwt } }))
            }
        }),
    );
    let http_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let http_addr = http_listener.local_addr().expect("addr");
    tokio::spawn(async move {
        let _ = axum::serve(http_listener, http_app).await;
    });
    let http_auth = WorkloadAuth::from_config(
        &NamespaceAuthConfig::Oidc {
            audience: "federation.namespaceapis.com".to_owned(),
            provider: OidcTokenProviderConfig::Http {
                url: format!("http://{http_addr}/token"),
                method: OidcHttpMethod::Post,
                audience_param: None,
                audience_field: Some("aud".to_owned()),
                response_field: Some("data.id_token".to_owned()),
                auth_env: Some("META_AUTH".to_owned()),
            },
        },
        &|k| (k == "META_AUTH").then(|| "meta-secret".to_owned()),
        clock.clone(),
    )
    .expect("http auth");
    let ns_http =
        NamespaceAuth::new(&iam_url, "tenant_http", http_auth, clock.clone()).expect("ns");
    assert_eq!(
        ns_http.bearer_token().await.expect("tok"),
        "ns_tenant_tok_3"
    );

    // 4. SelfIssuer provider (with real ES256 signature verification at mock IAM!)
    let (jwks_path, vk) = make_es256_jwks_file(&tmp);
    let (verified_iam_url, verified_iam) = start_mock_iam(clock.clone(), 300, Some(vk)).await;
    let self_src = Arc::new(
        SelfIssuerOidcSource::from_jwks_file(
            "https://code.rawkode.academy".to_owned(),
            "tartan:forge:prod".to_owned(),
            &jwks_path,
            300,
            clock.clone(),
        )
        .expect("self issuer"),
    );
    let ns_self = NamespaceAuth::new(
        &verified_iam_url,
        "tenant_self",
        WorkloadAuth::Oidc {
            audience: "federation.namespaceapis.com".to_owned(),
            source: self_src,
        },
        clock.clone(),
    )
    .expect("ns");
    assert_eq!(
        ns_self.bearer_token().await.expect("tok"),
        "ns_tenant_tok_1"
    );
    assert_eq!(verified_iam.exchanges.load(Ordering::SeqCst), 1);

    // 5. Dev-only StaticToken provider (never hits IAM)
    let static_auth = WorkloadAuth::from_config(
        &NamespaceAuthConfig::StaticToken {
            token_env: "DEV_NS_TOKEN".to_owned(),
        },
        &|k| (k == "DEV_NS_TOKEN").then(|| "dev-static-secret-token".to_owned()),
        clock.clone(),
    )
    .expect("static auth");
    let ns_static =
        NamespaceAuth::new(&iam_url, "tenant_dev", static_auth, clock.clone()).expect("ns");
    assert_eq!(
        ns_static.bearer_token().await.expect("tok"),
        "dev-static-secret-token"
    );
    let static_dbg = format!("{ns_static:?}");
    assert!(!static_dbg.contains("dev-static-secret-token"));
    assert_eq!(iam_state.exchanges.load(Ordering::SeqCst), 3);
}

#[tokio::test]
async fn caches_proactively_refreshes_and_retries_once_on_401() {
    let tmp = TempDir::new().expect("tempdir");
    let clock = Arc::new(FakeClock::new(1_760_000_000_000));
    let (iam_url, iam_state) = start_mock_iam(clock.clone(), 300, None).await;

    let token_file = tmp.path().join("oidc.jwt");
    std::fs::write(
        &token_file,
        make_jwt("wl", "federation.namespaceapis.com", 1_760_000_600),
    )
    .expect("write");

    let workload_auth = WorkloadAuth::from_config(
        &NamespaceAuthConfig::Oidc {
            audience: "federation.namespaceapis.com".to_owned(),
            provider: OidcTokenProviderConfig::File {
                path: token_file.display().to_string(),
            },
        },
        &|_| None,
        clock.clone(),
    )
    .expect("auth");
    let auth = Arc::new(
        NamespaceAuth::new(&iam_url, "dbjdlqg1sjeoq", workload_auth, clock.clone()).expect("ns"),
    );

    // First call exchanges once and caches.
    assert_eq!(auth.bearer_token().await.expect("t1"), "ns_tenant_tok_1");
    assert_eq!(
        auth.bearer_token().await.expect("t1 cached"),
        "ns_tenant_tok_1"
    );
    assert_eq!(iam_state.exchanges.load(Ordering::SeqCst), 1);

    // Advance 200s (< 240s = 80% of 300s / 60s skew) -> still cached!
    clock.advance_ms(200_000);
    assert_eq!(
        auth.bearer_token().await.expect("still cached"),
        "ns_tenant_tok_1"
    );
    assert_eq!(iam_state.exchanges.load(Ordering::SeqCst), 1);

    // Advance another 45s (245s >= 240s proactive refresh window) -> proactively re-exchanges!
    clock.advance_ms(45_000);
    assert_eq!(
        auth.bearer_token().await.expect("refreshed"),
        "ns_tenant_tok_2"
    );
    assert_eq!(iam_state.exchanges.load(Ordering::SeqCst), 2);

    // Wire up mock ComputeService that rejects `ns_tenant_tok_2` once with HTTP 401 and accepts
    // `ns_tenant_tok_3`.
    let rejected_once = Arc::new(AtomicBool::new(false));
    let rejected_srv = rejected_once.clone();
    let compute_app = Router::new().route(
        "/namespace.cloud.compute.v1beta.ComputeService/ListInstances",
        post(move |headers: HeaderMap| {
            let rejected = rejected_srv.clone();
            async move {
                let auth_hdr = headers
                    .get("authorization")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or_default();
                if auth_hdr == "Bearer ns_tenant_tok_2" && !rejected.swap(true, Ordering::SeqCst) {
                    return (
                        StatusCode::UNAUTHORIZED,
                        Json(json!({"code": "unauthenticated", "message": "token revoked"})),
                    );
                }
                assert_eq!(auth_hdr, "Bearer ns_tenant_tok_3");
                (StatusCode::OK, Json(json!({ "instances": [] })))
            }
        }),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let compute_url = format!("http://{}", listener.local_addr().expect("addr"));
    tokio::spawn(async move {
        let _ = axum::serve(listener, compute_app).await;
    });

    let cfg = NamespaceBackendConfig {
        runner: Default::default(),
        region_endpoint: compute_url,
        iam_endpoint: iam_url,
        tenant_id: "dbjdlqg1sjeoq".to_owned(),
        egress_allowlist: vec!["code.rawkode.academy:443".to_owned()],
        auth: NamespaceAuthConfig::StaticToken {
            token_env: "UNUSED".to_owned(),
        },
    };
    let backend = NamespaceRunnerBackend::new(
        "forge-test",
        &cfg,
        auth,
        clock,
        NamespaceBackendOptions::default(),
    )
    .expect("backend");

    let list = backend.list_managed().await.expect("401 retry succeeds");
    assert!(list.is_empty());
    assert!(rejected_once.load(Ordering::SeqCst));
    assert_eq!(iam_state.exchanges.load(Ordering::SeqCst), 3);
}

#[tokio::test]
async fn create_observe_find_reap_wire_contract_and_error_classification() {
    let clock = Arc::new(FakeClock::new(1_760_000_000_000));
    let seen_create = Arc::new(Mutex::new(Option::<Value>::None));
    let destroyed = Arc::new(Mutex::new(Vec::<String>::new()));
    let quota_next = Arc::new(AtomicBool::new(false));

    let seen_create_srv = seen_create.clone();
    let destroyed_srv = destroyed.clone();
    let quota_srv = quota_next.clone();

    let report_json = serde_json::to_vec(&json!({
        "schema_version": "1",
        "project_name": "tartan",
        "pipeline": "default",
        "selection": "executed",
        "status": "success",
        "context": {
            "sha": SHA_A,
            "base_sha": SHA_B,
            "metadata": {"run_id": "run_1", "attempt_id": "att_1"}
        },
        "tasks": [{"name": "docs", "status": "success", "duration_ms": 95}]
    }))
    .expect("json");
    let envelope = BootstrapEnvelope {
        exit_code: 0,
        signal: None,
        report_bytes_b64: Some(STANDARD.encode(&report_json)),
        report_error: None,
        report_oversized: false,
        head_sha_verified: true,
        base_sha_resolved: true,
        elapsed_ms: 150,
        log_tail: Some("ok".to_owned()),
        timed_out: false,
    };
    let envelope_stdout = serde_json::to_string(&envelope).expect("env json");
    let seen_run_cmd = Arc::new(Mutex::new(Option::<Value>::None));
    let seen_run_cmd_srv = seen_run_cmd.clone();

    let app = Router::new()
        .route(
            "/namespace.cloud.compute.v1beta.ComputeService/CreateInstance",
            post(move |Json(body): Json<Value>| {
                let seen = seen_create_srv.clone();
                let quota = quota_srv.clone();
                async move {
                    if quota.swap(false, Ordering::SeqCst) {
                        return (
                            StatusCode::TOO_MANY_REQUESTS,
                            Json(
                                json!({"code": "resource_exhausted", "message": "vcpu quota full"}),
                            ),
                        );
                    }
                    *seen.lock().await = Some(body.clone());
                    (
                        StatusCode::OK,
                        Json(json!({
                            "metadata": {
                                "instance_id": "ns-vm-01",
                                "status": "RUNNING",
                                "created_at": "2025-10-09T08:53:20Z",
                                "deadline": body["deadline"],
                                "labels": body["labels"],
                            }
                        })),
                    )
                }
            }),
        )
        .route(
            "/namespace.cloud.compute.v1beta.ComputeService/DescribeInstance",
            post(|Json(body): Json<Value>| async move {
                let id = body["instance_id"].as_str().unwrap_or_default();
                if id == "missing-vm" {
                    return (
                        StatusCode::NOT_FOUND,
                        Json(json!({"code": "not_found", "message": "gone"})),
                    );
                }
                (
                    StatusCode::OK,
                    Json(json!({
                        "metadata": {
                            "instance_id": id,
                            "status": "RUNNING",
                            "labels": [
                                {"name": LABEL_MANAGED, "value": "true"},
                                {"name": LABEL_FORGE_ID, "value": "forge-test"},
                                {"name": LABEL_REPO_ID, "value": "repo_1"},
                                {"name": LABEL_RUN_ID, "value": "run_1"},
                                {"name": LABEL_ATTEMPT_ID, "value": "att_1"},
                                {"name": LABEL_POOL, "value": "eu-west"}
                            ]
                        }
                    })),
                )
            }),
        )
        .route(
            "/namespace.cloud.compute.v1beta.ComputeService/WaitInstanceSync",
            post(|| async { (StatusCode::OK, Json(json!({}))) }),
        )
        .route(
            "/namespace.cloud.compute.v1beta.CommandService/RunCommandSync",
            post(move |Json(body): Json<Value>| {
                let seen_cmd = seen_run_cmd_srv.clone();
                async move {
                    *seen_cmd.lock().await = Some(body);
                    // `--detach` returns as soon as the bootstrap is running; the runner
                    // pushes its envelope to the forge later.
                    (
                        StatusCode::OK,
                        Json(json!({
                            "exit_code": 0,
                            "stdout": STANDARD.encode("started\n"),
                            "stderr": ""
                        })),
                    )
                }
            }),
        )
        .route(
            "/namespace.cloud.compute.v1beta.ComputeService/ListInstances",
            post(|Json(body): Json<Value>| async move {
                let filter = body["label_filter"].as_array().expect("label_filter list");
                assert_eq!(
                    filter[..2],
                    [
                        json!({"name": LABEL_MANAGED, "value": "true", "op": "EQUAL"}),
                        json!({"name": LABEL_FORGE_ID, "value": "forge-test", "op": "EQUAL"})
                    ]
                );
                (
                    StatusCode::OK,
                    Json(json!({
                        "instances": [{
                            "instance_id": "ns-vm-01",
                            "status": "RUNNING",
                            "created_at": "2025-10-09T08:53:20Z",
                            "deadline": "2025-10-09T09:08:20Z",
                            "labels": [
                                {"name": LABEL_MANAGED, "value": "true"},
                                {"name": LABEL_FORGE_ID, "value": "forge-test"},
                                {"name": LABEL_REPO_ID, "value": "repo_1"},
                                {"name": LABEL_RUN_ID, "value": "run_1"},
                                {"name": LABEL_ATTEMPT_ID, "value": "att_1"},
                                {"name": LABEL_POOL, "value": "eu-west"}
                            ]
                        }]
                    })),
                )
            }),
        )
        .route(
            "/namespace.cloud.compute.v1beta.ComputeService/DestroyInstance",
            post(move |Json(body): Json<Value>| {
                let destroyed = destroyed_srv.clone();
                async move {
                    let id = body["instance_id"].as_str().unwrap_or_default().to_owned();
                    let mut list = destroyed.lock().await;
                    if list.contains(&id) {
                        return (
                            StatusCode::NOT_FOUND,
                            Json(json!({"code": "not_found", "message": "already destroyed"})),
                        );
                    }
                    list.push(id);
                    (StatusCode::OK, Json(json!({})))
                }
            }),
        );

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let compute_url = format!("http://{}", listener.local_addr().expect("addr"));
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let cfg = NamespaceBackendConfig {
        runner: Default::default(),
        region_endpoint: compute_url.clone(),
        iam_endpoint: compute_url,
        tenant_id: "dbjdlqg1sjeoq".to_owned(),
        egress_allowlist: vec![
            "code.rawkode.academy:443".to_owned(),
            "github.com:443".to_owned(),
        ],
        auth: NamespaceAuthConfig::StaticToken {
            token_env: "UNUSED".to_owned(),
        },
    };
    let auth = Arc::new(
        NamespaceAuth::new(
            &cfg.iam_endpoint,
            &cfg.tenant_id,
            WorkloadAuth::StaticToken {
                token: "super-secret-ns-token".to_owned(),
            },
            clock.clone(),
        )
        .expect("auth"),
    );
    let backend = NamespaceRunnerBackend::new(
        "forge-test",
        &cfg,
        auth,
        clock,
        NamespaceBackendOptions::default(),
    )
    .expect("backend");

    // An image with neither tag nor digest is refused locally before any network call.
    let mut bad_req = sample_request();
    bad_req.runner_image = "nscr.io/dbjdlqg1sjeoq/tartan-ci-pilot".to_owned();
    assert!(matches!(
        backend.create(&bad_req).await,
        Err(BackendError::Permanent(_))
    ));

    // Quota failure maps to BackendError::QuotaExceeded.
    quota_next.store(true, Ordering::SeqCst);
    assert!(matches!(
        backend.create(&sample_request()).await,
        Err(BackendError::QuotaExceeded(_))
    ));

    // Valid create verifies exact wire payload (no shared volumes, no secret env, BLOCK egress).
    // Its environment lets this attempt reach one more host.
    let mut req = sample_request();
    req.extra_hosts = ["api.example.com".to_owned(), "github.com".to_owned()].into();
    let handle = backend.create(&req).await.expect("create");
    assert_eq!(handle.instance_id, "ns-vm-01");
    assert_eq!(handle.attempt_id, "att_1");
    assert_eq!(handle.pool.as_deref(), Some("eu-west"));
    assert!(handle.deadline_at_ms.is_some());

    let payload = seen_create.lock().await.clone().expect("recorded create");
    assert_eq!(payload["shape"]["os"], "linux");
    assert_eq!(payload["shape"]["machine_arch"], "amd64");
    assert_eq!(payload["shape"]["virtual_cpu"], 4);
    assert_eq!(payload["shape"]["memory_megabytes"], 8192);
    assert_eq!(label(&payload["labels"], LABEL_MANAGED), Some("true"));
    assert_eq!(
        label(&payload["labels"], LABEL_FORGE_ID),
        Some("forge-test")
    );
    assert_eq!(label(&payload["labels"], LABEL_REPO_ID), Some("repo_1"));
    assert_eq!(label(&payload["labels"], LABEL_RUN_ID), Some("run_1"));
    assert_eq!(label(&payload["labels"], LABEL_ATTEMPT_ID), Some("att_1"));
    assert_eq!(label(&payload["labels"], LABEL_POOL), Some("eu-west"));
    assert_eq!(payload["documented_purpose"], "Tartan CI attempt");
    assert_eq!(payload["network_policy"]["egress"]["mode"], "BLOCK");
    assert_eq!(
        payload["network_policy"]["egress"]["rules"],
        json!([
            {"op": "ALLOW", "matcher": {"match_domains": ["code.rawkode.academy"]}},
            {"op": "ALLOW", "matcher": {"match_domains": ["github.com"]}},
            {"op": "ALLOW", "matcher": {"match_domains": ["api.example.com"]}}
        ])
    );
    let container = &payload["containers"][0];
    assert_eq!(container["image_ref"], PINNED_IMAGE);
    assert_eq!(container["args"][0], "--standby");
    assert!(
        !container["args"]
            .as_array()
            .expect("args")
            .iter()
            .any(|v| v == "--spec-b64"),
        "CreateInstance PID 1 must run in --standby mode so it never races with RunCommandSync"
    );
    assert_eq!(container["volumes"], json!([]));
    assert_eq!(container["env_vars"], json!([]));
    assert_eq!(container["privileged"], json!(true));
    assert!(container.get("environment").is_none());
    let payload_text = payload.to_string();
    assert!(!payload_text.contains("super-secret-ns-token"));

    // find_by_attempt locates the instance and preserves pool label.
    let found = backend
        .find_by_attempt("att_1")
        .await
        .expect("find")
        .expect("some");
    assert_eq!(found.instance_id, "ns-vm-01");
    assert_eq!(found.pool.as_deref(), Some("eu-west"));

    // observe starts the detached bootstrap with one short RunCommandSync. Once it has
    // started, the attempt stays Running until the runner pushes its result.
    let obs1 = backend.observe("ns-vm-01", Some(&req)).await.expect("obs1");
    assert_eq!(obs1.phase, InstancePhase::Running);
    for _ in 0..40 {
        if seen_run_cmd.lock().await.is_some() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    for _ in 0..3 {
        let obs = backend.observe("ns-vm-01", Some(&req)).await.expect("obs");
        assert_eq!(
            obs.phase,
            InstancePhase::Running,
            "a started bootstrap stays Running until the runner pushes its result"
        );
    }

    // The forge hands the pushed envelope back through the launch request.
    let pushed = CreateInstanceRequest {
        runner_result: Some(envelope_stdout.clone()),
        ..sample_request()
    };
    let obs = backend
        .observe("ns-vm-01", Some(&pushed))
        .await
        .expect("obs with pushed result");
    match obs.phase {
        InstancePhase::Exited {
            exit_code,
            report_bytes,
            timed_out,
            cancelled,
            infra_error,
            diagnostics,
        } => {
            assert_eq!(exit_code, 0);
            assert!(!timed_out);
            assert!(!cancelled);
            assert!(infra_error.is_none());
            assert_eq!(report_bytes, Some(report_json.clone()));
            assert_eq!(diagnostics.log_tail.as_deref(), Some("ok"));
            assert_eq!(diagnostics.elapsed_ms, Some(150));
            assert!(!diagnostics.report_oversized);
        }
        other => panic!("unexpected phase: {other:?}"),
    }

    // Verify RegistryLogin.grant was NOT passed in --spec-b64 CLI args, and WAS passed via
    // Namespace's command.env_vars (an unknown field such as `environment` is ignored).
    let cmd_payload = seen_run_cmd
        .lock()
        .await
        .clone()
        .expect("recorded RunCommandSync");
    let cmd_args: Vec<String> =
        serde_json::from_value(cmd_payload["command"]["command"].clone()).expect("cmd args");
    let spec_b64 = cmd_args
        .windows(2)
        .find(|w| w[0] == "--spec-b64")
        .map(|w| w[1].clone())
        .expect("--spec-b64");
    let spec_raw = String::from_utf8(STANDARD.decode(&spec_b64).expect("b64")).expect("utf8");
    assert!(
        !spec_raw.contains("tartan_ci_"),
        "registry grant must NEVER appear in --spec-b64 CLI args: {spec_raw}"
    );
    assert!(cmd_payload["command"].get("environment").is_none());
    let env_var = |name: &str| {
        cmd_payload["command"]["env_vars"]
            .as_array()
            .expect("command.env_vars")
            .iter()
            .find(|var| var["name"] == name)
            .map(|var| var["value"].clone())
            .unwrap_or(serde_json::Value::Null)
    };
    let env_grant = env_var(REGISTRY_GRANT_ENV_VAR);
    let env_grant = env_grant.as_str().expect("grant in command.env_vars");
    assert!(env_grant.starts_with("tartan_ci_att_1_"));

    // The bootstrap is detached and told where and how to push its result.
    assert!(cmd_args.iter().any(|a| a == "--detach"));
    let result_url = cmd_args
        .windows(2)
        .find(|w| w[0] == "--result-url")
        .map(|w| w[1].clone())
        .expect("--result-url");
    assert_eq!(
        result_url,
        "https://code.rawkode.academy/-/ci/attempts/att_1/result"
    );
    assert_eq!(
        env_var(RESULT_TOKEN_ENV_VAR),
        json!(tartan_forge::ci::registry::result_secret(
            "att_1", "lease_1"
        ))
    );
    assert!(
        !cmd_args
            .iter()
            .any(|a| a.contains(&tartan_forge::ci::registry::result_secret(
                "att_1", "lease_1"
            ))),
        "the result token must never appear in argv"
    );
    let identity = tartan_forge::ci::registry::identity_secret("att_1", "lease_1");
    assert_eq!(env_var(IDENTITY_SECRET_ENV_VAR), json!(identity));
    assert!(
        !cmd_args.iter().any(|a| a.contains(&identity)) && !spec_raw.contains(&identity),
        "the identity secret must never appear in argv"
    );
    assert_eq!(
        env_var(INPUTS_ENV_VAR),
        json!(r#"{"TARTAN_INPUT_RELEASE_TRACK":"beta"}"#)
    );
    assert!(
        !cmd_args.iter().any(|a| a.contains("beta")) && !spec_raw.contains("beta"),
        "an input must never appear in argv"
    );

    // Calling observe() a second time BEFORE ack_result()/reap() MUST still return the same
    // completed Exited phase (never pop/lose the result before SQLite + S3 persist!).
    let obs_repeat = backend
        .observe("ns-vm-01", Some(&pushed))
        .await
        .expect("repeat obs");
    assert!(matches!(
        obs_repeat.phase,
        InstancePhase::Exited {
            exit_code: 0,
            report_bytes: Some(_),
            ..
        }
    ));
    backend.ack_result("ns-vm-01").await;

    // Missing instance returns NotFound on observe.
    assert!(matches!(
        backend.observe("missing-vm", None).await,
        Err(BackendError::NotFound(_))
    ));

    // Reap is idempotent (second reap gets HTTP 404 not_found and still returns Ok(())).
    backend.reap("ns-vm-01").await.expect("first reap");
    backend
        .reap("ns-vm-01")
        .await
        .expect("idempotent second reap");
    assert_eq!(*destroyed.lock().await, vec!["ns-vm-01".to_owned()]);
}

fn sample_request() -> CreateInstanceRequest {
    CreateInstanceRequest {
        repo_id: "repo_1".to_owned(),
        run_id: "run_1".to_owned(),
        attempt_id: "att_1".to_owned(),
        attempt_number: 1,
        project_name: "tartan".to_owned(),
        project_root: "projects/tartan".to_owned(),
        pipeline_name: "default".to_owned(),
        clone_url: "https://code.rawkode.academy/rawkode-academy/rawkode-academy.git".to_owned(),
        ref_name: "refs/heads/main".to_owned(),
        event: "push".to_owned(),
        head_sha: SHA_A.to_owned(),
        base_sha: Some(SHA_B.to_owned()),
        no_base_reason: None,
        runner_image: PINNED_IMAGE.to_owned(),
        cuenv_pin: "0.91.0".to_owned(),
        trust_tier: "standard".to_owned(),
        deadline_secs: 900,
        lease_token: "lease_1".to_owned(),
        pool: Some("eu-west".to_owned()),
        runner_result: None,
        extra_hosts: Default::default(),
        inputs: [("release-track".to_owned(), "beta".to_owned())].into(),
    }
}

/// `runner: "vm"`: the instance has no container, and the attempt is started on the VM itself
/// by the VM start script, which prepares the VM from the runner image first.
#[tokio::test]
async fn vm_runner_creates_no_container_and_starts_the_attempt_on_the_vm() {
    let clock = Arc::new(FakeClock::new(1_760_000_000_000));
    let seen_create = Arc::new(Mutex::new(Option::<Value>::None));
    let seen_commands = Arc::new(Mutex::new(Vec::<Value>::new()));
    let (seen_create_srv, seen_commands_srv) = (seen_create.clone(), seen_commands.clone());
    let app = Router::new()
        .route(
            "/namespace.cloud.compute.v1beta.ComputeService/CreateInstance",
            post(move |Json(body): Json<Value>| {
                let seen = seen_create_srv.clone();
                async move {
                    *seen.lock().await = Some(body.clone());
                    Json(json!({"metadata": {
                        "instance_id": "ns-vm-02",
                        "status": "RUNNING",
                        "deadline": body["deadline"],
                        "labels": body["labels"],
                    }}))
                }
            }),
        )
        .route(
            "/namespace.cloud.compute.v1beta.ComputeService/DescribeInstance",
            post(|| async {
                Json(json!({"metadata": {
                    "instance_id": "ns-vm-02",
                    "status": "RUNNING",
                    "labels": [{"name": LABEL_ATTEMPT_ID, "value": "att_1"}]
                }}))
            }),
        )
        .route(
            "/namespace.cloud.compute.v1beta.ComputeService/WaitInstanceSync",
            post(|| async { Json(json!({})) }),
        )
        .route(
            "/namespace.cloud.compute.v1beta.CommandService/RunCommandSync",
            post(move |Json(body): Json<Value>| {
                let seen = seen_commands_srv.clone();
                async move {
                    seen.lock().await.push(body);
                    Json(json!({"exit_code": 0, "stdout": STANDARD.encode("started\n"), "stderr": ""}))
                }
            }),
        );
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let url = format!("http://{}", listener.local_addr().expect("addr"));
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    let cfg = NamespaceBackendConfig {
        runner: RunnerPlacement::Vm,
        region_endpoint: url.clone(),
        iam_endpoint: url,
        tenant_id: "dbjdlqg1sjeoq".to_owned(),
        egress_allowlist: vec!["code.rawkode.academy:443".to_owned()],
        auth: NamespaceAuthConfig::StaticToken {
            token_env: "UNUSED".to_owned(),
        },
    };
    let auth = Arc::new(
        NamespaceAuth::new(
            &cfg.iam_endpoint,
            &cfg.tenant_id,
            WorkloadAuth::StaticToken {
                token: "ns-token".to_owned(),
            },
            clock.clone(),
        )
        .expect("auth"),
    );
    let backend = NamespaceRunnerBackend::new(
        "forge-test",
        &cfg,
        auth,
        clock,
        NamespaceBackendOptions::default(),
    )
    .expect("backend");

    let req = sample_request();
    backend.create(&req).await.expect("create");
    let create = seen_create.lock().await.clone().expect("recorded create");
    assert_eq!(
        create["containers"],
        json!([]),
        "a VM attempt has no container"
    );
    assert_eq!(create["network_policy"]["egress"]["mode"], "BLOCK");

    let observed = backend
        .observe("ns-vm-02", Some(&req))
        .await
        .expect("observe");
    assert_eq!(observed.phase, InstancePhase::Running);
    for _ in 0..40 {
        if !seen_commands.lock().await.is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    let start = seen_commands
        .lock()
        .await
        .first()
        .cloned()
        .expect("start command");
    assert!(
        start.get("target_container_name").is_none(),
        "the start command runs on the VM, not in a container: {start}"
    );
    let command: Vec<String> =
        serde_json::from_value(start["command"]["command"].clone()).expect("command");
    assert_eq!(command[..2], ["/bin/sh".to_owned(), "-c".to_owned()]);
    assert!(
        command[2].contains("docker cp"),
        "VM start script prepares the VM"
    );
    assert_eq!(command[3], "tartan-vm-start");
    assert_eq!(command[4], PINNED_IMAGE);
    assert_eq!(command[5], (req.deadline_secs + 60).to_string());
    assert_eq!(command[6], "--detach");
    assert!(command.iter().any(|arg| arg == "--spec-b64"));
    let names: Vec<&str> = start["command"]["env_vars"]
        .as_array()
        .expect("env_vars")
        .iter()
        .filter_map(|var| var["name"].as_str())
        .collect();
    assert!(names.contains(&RESULT_TOKEN_ENV_VAR));
    assert!(names.contains(&REGISTRY_GRANT_ENV_VAR));

    // The runner's log is read on the VM too.
    let _ = backend.runner_log("ns-vm-02").await;
    let commands = seen_commands.lock().await.clone();
    let log_read = commands.last().expect("log read");
    assert!(log_read.get("target_container_name").is_none());
    assert_eq!(log_read["command"]["command"][1], "--print-log");
}

#[tokio::test]
async fn vertical_slice_namespace_backend_executes_real_bootstrap_and_validates_report() {
    use std::path::Path;
    use std::process::Command;
    use tartan_attempt_bootstrap::{BootstrapLaunchSpec, BootstrapOptions, run_attempt};
    use tartan_forge::ci::{ExpectedReportContext, validate_exit_zero_report};

    let tmp = TempDir::new().expect("tempdir");
    let bare = tmp.path().join("origin.git");
    let work = tmp.path().join("seed");
    std::fs::create_dir_all(&bare).expect("bare");
    std::fs::create_dir_all(&work).expect("work");

    let run_git = |dir: &Path, args: &[&str]| -> String {
        let out = Command::new("git")
            .current_dir(dir)
            .args(args)
            .env("GIT_AUTHOR_NAME", "T")
            .env("GIT_AUTHOR_EMAIL", "t@t.local")
            .env("GIT_COMMITTER_NAME", "T")
            .env("GIT_COMMITTER_EMAIL", "t@t.local")
            .output()
            .expect("git");
        assert!(out.status.success(), "{args:?}");
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    };

    run_git(&bare, &["init", "--bare", "-q"]);
    run_git(&work, &["init", "-q", "-b", "main"]);
    std::fs::write(work.join("a.txt"), "v1\n").expect("a");
    run_git(&work, &["add", "."]);
    run_git(&work, &["commit", "-q", "-m", "base"]);
    let base_sha = run_git(&work, &["rev-parse", "HEAD"]);
    std::fs::write(work.join("b.txt"), "v2\n").expect("b");
    run_git(&work, &["add", "."]);
    run_git(&work, &["commit", "-q", "-m", "head"]);
    let head_sha = run_git(&work, &["rev-parse", "HEAD"]);
    run_git(
        &work,
        &["remote", "add", "origin", bare.to_str().expect("u")],
    );
    run_git(&work, &["push", "-q", "origin", "main"]);

    let stub_cuenv = tmp.path().join("stub-cuenv.sh");
    let stub_script = format!(
        r#"#!/usr/bin/env bash
set -euo pipefail
RFD=""
while [[ $# -gt 0 ]]; do
  case "$1" in
    --report-fd) RFD="$2"; shift 2 ;;
    *) shift ;;
  esac
done
cat <<'JSON' >&"$RFD"
{{"schema_version":"1","project_name":"tartan","pipeline":"default","selection":"executed","status":"success","context":{{"sha":"{head_sha}","base_sha":"{base_sha}","metadata":{{"run_id":"run_vs","attempt_id":"att_vs"}}}},"tasks":[{{"name":"docs","status":"success","duration_ms":33}}]}}
JSON
"#
    );
    std::fs::write(&stub_cuenv, stub_script).expect("write stub");
    std::fs::set_permissions(&stub_cuenv, std::fs::Permissions::from_mode(0o755)).expect("chmod");

    let exec_root = tmp.path().join("vm-fs");
    let stub_for_srv = stub_cuenv.clone();
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let url = format!("http://{}", listener.local_addr().expect("addr"));
    let cell_endpoint = format!("{url}/ord4");
    let regional_run_calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let regional_run_calls_srv = regional_run_calls.clone();
    let run_calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let run_calls_srv = run_calls.clone();
    // What the detached runner would POST to the forge's result URL.
    let pushed = Arc::new(Mutex::new(Option::<(String, String)>::None));
    let pushed_srv = pushed.clone();
    let app = Router::new()
        .route(
            "/namespace.cloud.compute.v1beta.ComputeService/CreateInstance",
            post(|Json(body): Json<Value>| async move {
                (
                    StatusCode::OK,
                    Json(json!({
                        "metadata": {
                            "instance_id": "ns-vs-1",
                            "status": "RUNNING",
                            "deadline": body["deadline"],
                            "labels": body["labels"],
                        }
                    })),
                )
            }),
        )
        .route(
            "/namespace.cloud.compute.v1beta.ComputeService/DescribeInstance",
            post(move || {
                let cell_endpoint = cell_endpoint.clone();
                async move {
                (
                    StatusCode::OK,
                    // Namespace answers in protojson camelCase.
                    Json(json!({
                        "extendedMetadata": {"commandServiceEndpoint": cell_endpoint},
                        "metadata": {
                            "instance_id": "ns-vs-1",
                            "status": "RUNNING",
                            "labels": [
                                {"name": LABEL_MANAGED, "value": "true"},
                                {"name": LABEL_FORGE_ID, "value": "forge-vs"},
                                {"name": LABEL_REPO_ID, "value": "repo_vs"},
                                {"name": LABEL_RUN_ID, "value": "run_vs"},
                                {"name": LABEL_ATTEMPT_ID, "value": "att_vs"}
                            ]
                        }
                    })),
                )
                }
            }),
        )
        .route(
            "/namespace.cloud.compute.v1beta.ComputeService/WaitInstanceSync",
            post(|| async { (StatusCode::OK, Json(json!({}))) }),
        )
        .route(
            "/namespace.cloud.compute.v1beta.CommandService/RunCommandSync",
            post(move || {
                // The regional endpoint cannot reach instances placed in another cluster.
                regional_run_calls_srv.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                async {
                    (
                        StatusCode::SERVICE_UNAVAILABLE,
                        Json(json!({
                            "code": "unavailable",
                            "message": "connection error: desc = \"transport: Error while dialing: dial tcp 10.0.0.2:2000: i/o timeout\""
                        })),
                    )
                }
            }),
        )
        .route(
            "/ord4/namespace.cloud.compute.v1beta.CommandService/RunCommandSync",
            post(move |Json(body): Json<Value>| {
                let exec_root = exec_root.clone();
                let stub = stub_for_srv.clone();
                let run_calls = run_calls_srv.clone();
                let pushed = pushed_srv.clone();
                async move {
                    let failure = match run_calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) {
                        // Namespace can answer before the instance's agent is reachable.
                        0 => Some(
                            "connection error: desc = \"transport: Error while dialing: dial tcp 10.0.0.2:2000: connect: network is unreachable\"",
                        ),
                        // It can also drop the connection while the start is under way.
                        1 => Some(
                            "upstream connect error or disconnect/reset before headers. reset reason: connection termination",
                        ),
                        _ => None,
                    };
                    if let Some(message) = failure {
                        return (
                            StatusCode::SERVICE_UNAVAILABLE,
                            Json(json!({"code": "unavailable", "message": message})),
                        );
                    }
                    let cmd: Vec<String> =
                        serde_json::from_value(body["command"]["command"].clone()).expect("cmd");
                    let spec: BootstrapLaunchSpec = cmd
                        .windows(2)
                        .find(|w| w[0] == "--spec-b64")
                        .and_then(|w| STANDARD.decode(&w[1]).ok())
                        .and_then(|raw| serde_json::from_slice(&raw).ok())
                        .expect("spec");
                    let opts = BootstrapOptions {
                        work_dir: exec_root.join("work"),
                        control_dir: exec_root.join("control"),
                        runtime_dir: exec_root.join("runtime"),
                        cuenv_bin: stub,
                        git_bin: "git".into(),
                        prebaked_cue_gen: None,
                        npm_cache_dir: None,
                        runner_uid: None,
                        runner_gid: None,
                        drop_privs: false,
                        runner_path: None,
                        allow_local_clone_url: true,
                        ..BootstrapOptions::default()
                    };
                    assert!(cmd.iter().any(|a| a == "--detach"));
                    let result_url = cmd
                        .windows(2)
                        .find(|w| w[0] == "--result-url")
                        .map(|w| w[1].clone())
                        .expect("--result-url");
                    // The detached child runs the attempt after RunCommandSync returns.
                    tokio::task::spawn_blocking(move || {
                        let envelope = run_attempt(&spec, &opts);
                        let body = tartan_attempt_bootstrap::pushable_result(&envelope)
                            .expect("pushable");
                        *pushed.blocking_lock() = Some((result_url, body));
                    });
                    (
                        StatusCode::OK,
                        Json(json!({
                            "exit_code": 0,
                            "stdout": STANDARD.encode("started\n"),
                            "stderr": ""
                        })),
                    )
                }
            }),
        )
        .route(
            "/namespace.cloud.compute.v1beta.ComputeService/DestroyInstance",
            post(|| async { (StatusCode::OK, Json(json!({}))) }),
        );

    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let clock = Arc::new(FakeClock::new(1_760_000_000_000));
    let cfg = NamespaceBackendConfig {
        runner: Default::default(),
        region_endpoint: url.clone(),
        iam_endpoint: url,
        tenant_id: "dbjdlqg1sjeoq".to_owned(),
        egress_allowlist: vec!["code.rawkode.academy:443".to_owned()],
        auth: NamespaceAuthConfig::StaticToken {
            token_env: "UNUSED".to_owned(),
        },
    };
    let auth = Arc::new(
        NamespaceAuth::new(
            &cfg.iam_endpoint,
            &cfg.tenant_id,
            WorkloadAuth::StaticToken {
                token: "dev-tok".to_owned(),
            },
            clock.clone(),
        )
        .expect("auth"),
    );
    let backend = NamespaceRunnerBackend::new(
        "forge-vs",
        &cfg,
        auth,
        clock,
        NamespaceBackendOptions {
            command_connect_grace: std::time::Duration::from_secs(1),
            // The clone URL is a local path, so name the forge explicitly.
            result_base_url: Some("https://forge.test".to_owned()),
            ..NamespaceBackendOptions::default()
        },
    )
    .expect("backend");

    let req = CreateInstanceRequest {
        repo_id: "repo_vs".to_owned(),
        run_id: "run_vs".to_owned(),
        attempt_id: "att_vs".to_owned(),
        attempt_number: 1,
        project_name: "tartan".to_owned(),
        project_root: ".".to_owned(),
        pipeline_name: "default".to_owned(),
        clone_url: bare.display().to_string(),
        ref_name: "refs/heads/main".to_owned(),
        event: "push".to_owned(),
        head_sha: head_sha.clone(),
        base_sha: Some(base_sha.clone()),
        no_base_reason: None,
        runner_image: PINNED_IMAGE.to_owned(),
        cuenv_pin: "0.91.0".to_owned(),
        trust_tier: "standard".to_owned(),
        deadline_secs: 900,
        lease_token: "lease_vs".to_owned(),
        pool: None,
        runner_result: None,
        extra_hosts: Default::default(),
        inputs: Default::default(),
    };

    let handle = backend.create(&req).await.expect("create");
    let _ = backend
        .observe(&handle.instance_id, Some(&req))
        .await
        .expect("start cmd");

    let mut exited = None;
    for _ in 0..400 {
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        // The forge records the pushed result on the attempt and hands it back on observe.
        let runner_result = pushed.lock().await.as_ref().map(|(url, body)| {
            assert_eq!(url, "https://forge.test/-/ci/attempts/att_vs/result");
            body.clone()
        });
        let observed_req = CreateInstanceRequest {
            runner_result,
            ..req.clone()
        };
        let obs = backend
            .observe(&handle.instance_id, Some(&observed_req))
            .await
            .expect("obs");
        if matches!(obs.phase, InstancePhase::Exited { .. }) {
            exited = Some(obs.phase);
            break;
        }
    }
    assert_eq!(
        run_calls.load(std::sync::atomic::Ordering::SeqCst),
        3,
        "RunCommandSync is retried after an unreachable agent and after a dropped connection"
    );
    assert_eq!(
        regional_run_calls.load(std::sync::atomic::Ordering::SeqCst),
        0,
        "RunCommandSync goes to the instance's command_service_endpoint, not the region"
    );
    let Some(InstancePhase::Exited {
        exit_code,
        report_bytes,
        ..
    }) = exited
    else {
        panic!("expected Exited from real bootstrap vertical slice");
    };
    assert_eq!(exit_code, 0);
    let outcome = validate_exit_zero_report(
        report_bytes.as_deref(),
        ExpectedReportContext {
            run_id: "run_vs",
            attempt_id: "att_vs",
            head_sha: &head_sha,
            base_sha: Some(&base_sha),
            no_base_reason: None,
            project_name: "tartan",
            pipeline_name: "default",
        },
    );
    assert_eq!(outcome.state_str(), "passed");
    backend.reap(&handle.instance_id).await.expect("reap");
}

#[tokio::test]
async fn multibyte_utf8_error_truncation_never_panics() {
    // 255 ASCII bytes + a 4-byte emoji ("🚀") puts byte 256 right inside the multi-byte char.
    let multibyte_body = format!("{}{}", "a".repeat(255), "🚀".repeat(16));
    let body_iam = multibyte_body.clone();
    let body_compute = multibyte_body;

    let app = Router::new()
        .route(
            "/namespace.cloud.iam.v1beta.TokenService/IssueTenantTokenWithOIDC",
            post(move || {
                let body = body_iam.clone();
                async move { (StatusCode::BAD_REQUEST, body) }
            }),
        )
        .route(
            "/namespace.cloud.compute.v1beta.ComputeService/ListInstances",
            post(move || {
                let body = body_compute.clone();
                async move { (StatusCode::BAD_REQUEST, body) }
            }),
        );
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let url = format!("http://{}", listener.local_addr().expect("addr"));
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let tmp = TempDir::new().expect("tempdir");
    let token_file = tmp.path().join("oidc.jwt");
    std::fs::write(
        &token_file,
        make_jwt("wl", "federation.namespaceapis.com", 1_760_000_600),
    )
    .expect("write");
    let clock = Arc::new(FakeClock::new(1_760_000_000_000));

    // Exercise IAM error truncation.
    let oidc_auth = WorkloadAuth::from_config(
        &NamespaceAuthConfig::Oidc {
            audience: "federation.namespaceapis.com".to_owned(),
            provider: OidcTokenProviderConfig::File {
                path: token_file.display().to_string(),
            },
        },
        &|_| None,
        clock.clone(),
    )
    .expect("auth");
    let ns_auth = NamespaceAuth::new(&url, "t1", oidc_auth, clock.clone()).expect("ns");
    let iam_err = ns_auth.bearer_token().await.expect_err("expected error");
    assert!(matches!(iam_err, BackendError::Permanent(_)));

    // Exercise Compute RPC error truncation.
    let cfg = NamespaceBackendConfig {
        runner: Default::default(),
        region_endpoint: url.clone(),
        iam_endpoint: url,
        tenant_id: "t1".to_owned(),
        egress_allowlist: Vec::new(),
        auth: NamespaceAuthConfig::StaticToken {
            token_env: "UNUSED".to_owned(),
        },
    };
    let static_ns_auth = Arc::new(
        NamespaceAuth::new(
            &cfg.iam_endpoint,
            &cfg.tenant_id,
            WorkloadAuth::StaticToken {
                token: "tok".to_owned(),
            },
            clock.clone(),
        )
        .expect("auth"),
    );
    let backend = NamespaceRunnerBackend::new(
        "forge-utf8",
        &cfg,
        static_ns_auth,
        clock,
        NamespaceBackendOptions::default(),
    )
    .expect("backend");
    let rpc_err = backend.list_managed().await.expect_err("expected error");
    assert!(matches!(rpc_err, BackendError::Permanent(_)));
}

#[tokio::test]
async fn list_managed_paginates_reattach_works_and_bounds_and_validation_hold() {
    let clock = Arc::new(FakeClock::new(1_760_000_000_000));

    // 1. Reject non-loopback http:// and invalid egress :port entries upfront.
    let bad_auth = NamespaceAuth::new(
        "http://iam.namespaceapis.com",
        "t1",
        WorkloadAuth::StaticToken {
            token: "tok".to_owned(),
        },
        clock.clone(),
    );
    assert!(matches!(bad_auth, Err(BackendError::Permanent(_))));

    let ok_auth = Arc::new(
        NamespaceAuth::new(
            "https://iam.namespaceapis.com",
            "t1",
            WorkloadAuth::StaticToken {
                token: "tok".to_owned(),
            },
            clock.clone(),
        )
        .expect("https auth"),
    );
    for bad_egress in [
        "example.com:",
        "example.com:0",
        "example.com:99999",
        "example.com:abc",
        "https://example.com",
        "example.com/path",
    ] {
        let cfg = NamespaceBackendConfig {
            runner: Default::default(),
            region_endpoint: "https://eu.compute.namespaceapis.com".to_owned(),
            iam_endpoint: "https://iam.namespaceapis.com".to_owned(),
            tenant_id: "t1".to_owned(),
            egress_allowlist: vec![bad_egress.to_owned()],
            auth: NamespaceAuthConfig::StaticToken {
                token_env: "UNUSED".to_owned(),
            },
        };
        assert!(
            matches!(
                NamespaceRunnerBackend::new(
                    "forge-bad-egress",
                    &cfg,
                    ok_auth.clone(),
                    clock.clone(),
                    NamespaceBackendOptions::default(),
                ),
                Err(BackendError::Permanent(_))
            ),
            "expected egress entry {bad_egress:?} to be rejected"
        );
    }

    // 2. Paginated ListInstances + crash-recovery re-attach on a fresh backend + oversized stream cap.
    let oversized_env = BootstrapEnvelope {
        exit_code: 0,
        signal: None,
        report_bytes_b64: None,
        report_error: Some("report exceeded limit".to_owned()),
        report_oversized: true,
        head_sha_verified: true,
        base_sha_resolved: true,
        elapsed_ms: 42,
        log_tail: Some("big".to_owned()),
        timed_out: false,
    };
    let oversized_stdout = serde_json::to_string(&oversized_env).expect("json");
    let pushed_oversized = oversized_stdout.clone();

    let app = Router::new()
        .route(
            "/namespace.cloud.compute.v1beta.ComputeService/ListInstances",
            post(|Json(body): Json<Value>| async move {
                match body.get("pagination_cursor").and_then(Value::as_str) {
                    None => (
                        StatusCode::OK,
                        Json(json!({
                            "instances": [{
                                "instance_id": "vm-page-1",
                                "status": "RUNNING",
                                "labels": [
                                    {"name": LABEL_MANAGED, "value": "true"},
                                    {"name": LABEL_FORGE_ID, "value": "forge-page"},
                                    {"name": LABEL_REPO_ID, "value": "r1"},
                                    {"name": LABEL_RUN_ID, "value": "run1"},
                                    {"name": LABEL_ATTEMPT_ID, "value": "att1"},
                                    {"name": LABEL_POOL, "value": "pool-a"}
                                ]
                            }],
                            "pagination_cursor": "cursor-page-2"
                        })),
                    ),
                    Some("cursor-page-2") => (
                        StatusCode::OK,
                        Json(json!({
                            "instances": [{
                                "instance_id": "vm-page-2",
                                "status": "RUNNING",
                                "labels": [
                                    {"name": LABEL_MANAGED, "value": "true"},
                                    {"name": LABEL_FORGE_ID, "value": "forge-page"},
                                    {"name": LABEL_REPO_ID, "value": "r2"},
                                    {"name": LABEL_RUN_ID, "value": "run2"},
                                    {"name": LABEL_ATTEMPT_ID, "value": "att2"},
                                    {"name": LABEL_POOL, "value": "pool-b"}
                                ]
                            }]
                        })),
                    ),
                    _ => (StatusCode::OK, Json(json!({ "instances": [] }))),
                }
            }),
        )
        .route(
            "/namespace.cloud.compute.v1beta.ComputeService/DescribeInstance",
            post(|| async {
                (
                    StatusCode::OK,
                    Json(json!({
                        "metadata": {
                            "instance_id": "vm-reattach",
                            "status": "RUNNING",
                            "labels": [
                                {"name": LABEL_MANAGED, "value": "true"},
                                {"name": LABEL_FORGE_ID, "value": "forge-page"},
                                {"name": LABEL_REPO_ID, "value": "repo_1"},
                                {"name": LABEL_RUN_ID, "value": "run_1"},
                                {"name": LABEL_ATTEMPT_ID, "value": "att_1"}
                            ]
                        }
                    })),
                )
            }),
        )
        .route(
            "/namespace.cloud.compute.v1beta.ComputeService/WaitInstanceSync",
            post(|| async { (StatusCode::OK, Json(json!({}))) }),
        )
        .route(
            "/namespace.cloud.compute.v1beta.CommandService/RunCommandSync",
            post(move || {
                let stdout = oversized_stdout.clone();
                async move {
                    (
                        StatusCode::OK,
                        Json(json!({
                            "exit_code": 0,
                            "stdout": STANDARD.encode(stdout),
                            "stderr": ""
                        })),
                    )
                }
            }),
        )
        .route(
            "/namespace.cloud.iam.v1beta.TokenService/IssueTenantTokenWithOIDC",
            post(|| async { (StatusCode::OK, "x".repeat(128 * 1024)) }),
        );

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let url = format!("http://{}", listener.local_addr().expect("addr"));
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    // Oversized IAM response is rejected by bounded streaming reader.
    let tmp = TempDir::new().expect("tmp");
    let token_file = tmp.path().join("oidc.jwt");
    std::fs::write(
        &token_file,
        make_jwt("wl", "federation.namespaceapis.com", 1_760_000_600),
    )
    .expect("write");
    let oidc_auth = WorkloadAuth::from_config(
        &NamespaceAuthConfig::Oidc {
            audience: "federation.namespaceapis.com".to_owned(),
            provider: OidcTokenProviderConfig::File {
                path: token_file.display().to_string(),
            },
        },
        &|_| None,
        clock.clone(),
    )
    .expect("oidc");
    let ns_auth_oversized = NamespaceAuth::new(&url, "t1", oidc_auth, clock.clone()).expect("auth");
    let oversized_err = ns_auth_oversized
        .bearer_token()
        .await
        .expect_err("oversized IAM must fail");
    assert!(matches!(oversized_err, BackendError::Permanent(_)));

    let cfg = NamespaceBackendConfig {
        runner: Default::default(),
        region_endpoint: url.clone(),
        iam_endpoint: url,
        tenant_id: "t1".to_owned(),
        egress_allowlist: vec!["code.rawkode.academy:443".to_owned()],
        auth: NamespaceAuthConfig::StaticToken {
            token_env: "UNUSED".to_owned(),
        },
    };
    let static_auth = Arc::new(
        NamespaceAuth::new(
            &cfg.iam_endpoint,
            &cfg.tenant_id,
            WorkloadAuth::StaticToken {
                token: "tok".to_owned(),
            },
            clock.clone(),
        )
        .expect("auth"),
    );
    let fresh_backend = NamespaceRunnerBackend::new(
        "forge-page",
        &cfg,
        static_auth,
        clock,
        NamespaceBackendOptions {
            // Also verify tiny grace does not spin at Duration::ZERO.
            command_connect_grace: std::time::Duration::from_millis(5),
            ..NamespaceBackendOptions::default()
        },
    )
    .expect("backend");

    // Multi-page list_managed returns instances from both pages with pool labels intact.
    let managed = fresh_backend.list_managed().await.expect("list");
    assert_eq!(managed.len(), 2);
    assert_eq!(managed[0].instance_id, "vm-page-1");
    assert_eq!(managed[0].pool.as_deref(), Some("pool-a"));
    assert_eq!(managed[1].instance_id, "vm-page-2");
    assert_eq!(managed[1].pool.as_deref(), Some("pool-b"));

    // Crash-recovery re-attach: `fresh_backend` never saw `create()`, yet `observe` with
    // `Some(&req)` re-issues the (idempotent) detached start, and the result the runner
    // pushed surfaces `ExitDiagnostics::report_oversized` without allocating a dummy 1 MiB Vec.
    let req = sample_request();
    let obs = fresh_backend
        .observe("vm-reattach", Some(&req))
        .await
        .expect("reattach");
    assert_eq!(obs.phase, InstancePhase::Running);
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    let obs = fresh_backend
        .observe("vm-reattach", Some(&req))
        .await
        .expect("poll");
    assert_eq!(obs.phase, InstancePhase::Running);

    let pushed_req = CreateInstanceRequest {
        runner_result: Some(pushed_oversized),
        ..sample_request()
    };
    let final_obs = fresh_backend
        .observe("vm-reattach", Some(&pushed_req))
        .await
        .expect("pushed");
    match final_obs.phase {
        InstancePhase::Exited {
            exit_code,
            report_bytes,
            diagnostics,
            ..
        } => {
            assert_eq!(exit_code, 0);
            assert!(
                report_bytes.is_none(),
                "oversized report must NOT allocate a 1 MiB dummy Vec"
            );
            assert!(diagnostics.report_oversized);
            assert_eq!(diagnostics.log_tail.as_deref(), Some("big"));
        }
        other => panic!("unexpected phase: {other:?}"),
    }
}
