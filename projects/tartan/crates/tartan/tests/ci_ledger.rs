//! End-to-end M1 CI ledger, control actor, fake runner backend, and HTTP gateway tests.
//!
//! Needs a Rivet engine binary: set `RIVET_ENGINE_BINARY_PATH` (see `scripts/e2e.sh`).

mod common;

use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use async_trait::async_trait;
use object_store::ObjectStoreExt as _;
use rivetkit::Registry;
use serde_json::{Value, json};
use tartan::{GatewayState, RegistryStore, router};
use tartan_config::deployment::{CiBackendConfig, CiDeploymentConfig, Readers};
use tartan_forge::ci::{FakeRunnerBackend, FakeScript, FakeTaskResult};
use tartan_forge::{
    CiAdmissionsStatus, CiCheckView, CiRunDetail, CiRunSummary, DispatchCiReply, Extensions,
    GitHost, IngestRefUpdate, ManualDispatchCi, ReadEvents, ReconcileCi, RecordRefEvents, RefEvent,
    Services, ci_control_handle, ci_ledger_handle, install_services, register_actors, repo_handle,
};
use tartan_identity_api::TokenScope;

const WEBHOOK_SECRET: &[u8] = b"test-ci-webhook-secret";
const SHA_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const SHA_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const SHA_C: &str = "cccccccccccccccccccccccccccccccccccccccc";
const SHA_D: &str = "dddddddddddddddddddddddddddddddddddddddd";
const SHA_E: &str = "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee";
const ZERO_SHA: &str = "0000000000000000000000000000000000000000";
const RUNNER_IMAGE: &str = "ghcr.io/rawkode-academy/tartan-runner@sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

#[derive(Default)]
struct NoopGitHost;

#[async_trait]
impl GitHost for NoopGitHost {
    async fn create_repo(&self, _owner: &str, _name: &str) -> Result<()> {
        Ok(())
    }
    async fn delete_repo(&self, _owner: &str, _name: &str) -> Result<()> {
        Ok(())
    }
    fn clone_url(&self, owner: &str, name: &str) -> String {
        format!("http://git.test/{owner}/{name}.git")
    }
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

struct CiTestEnv {
    base: String,
    http: reqwest::Client,
    client: rivetkit::client::Client,
    fake: Arc<FakeRunnerBackend>,
    clock: Arc<common::TestClock>,
    objects: Arc<dyn object_store::ObjectStore>,
    owner_token: String,
    writer_token: String,
    reader_token: String,
    repo_id: String,
    repo_path: String,
    git_location: String,
}

impl CiTestEnv {
    async fn create_repo(&self, group: &str, repo: &str) -> (String, String, String) {
        let g = self
            .http
            .post(format!("{}/-/api/tree", self.base))
            .bearer_auth(&self.owner_token)
            .json(&json!({"kind": "group", "slug": group}))
            .send()
            .await
            .expect("create group");
        assert!(
            g.status().is_success() || g.status().as_u16() == 409,
            "create group status {}",
            g.status()
        );
        let r = self
            .http
            .post(format!("{}/-/api/tree/{group}", self.base))
            .bearer_auth(&self.owner_token)
            .json(&json!({"kind": "repo", "slug": repo}))
            .send()
            .await
            .expect("create repo");
        assert_eq!(r.status(), 201, "create repo");
        let node: Value = r.json().await.expect("node json");
        (
            node["id"].as_str().expect("id").to_owned(),
            node["path"].as_str().expect("path").to_owned(),
            node["git_location"]
                .as_str()
                .expect("git_location")
                .to_owned(),
        )
    }

    async fn reconcile(&self, repo_id: &str, sync_repo_events: bool) {
        ci_ledger_handle(&self.client, repo_id, None)
            .expect("ledger handle")
            .send(ReconcileCi { sync_repo_events })
            .await
            .expect("reconcile ci");
    }

    async fn dispatch_manual(&self, token: &str, body: Value) -> reqwest::Response {
        self.http
            .post(format!(
                "{}/-/api/tree/{}/-/ci/dispatch",
                self.base, self.repo_path
            ))
            .bearer_auth(token)
            .json(&body)
            .send()
            .await
            .expect("dispatch request")
    }

    async fn get_run(&self, token: &str, run_id: &str) -> reqwest::Response {
        self.http
            .get(format!(
                "{}/-/api/tree/{}/-/ci/runs/{run_id}",
                self.base, self.repo_path
            ))
            .bearer_auth(token)
            .send()
            .await
            .expect("get run")
    }

    async fn list_runs(&self, token: &str) -> Vec<CiRunSummary> {
        let resp = self
            .http
            .get(format!(
                "{}/-/api/tree/{}/-/ci/runs",
                self.base, self.repo_path
            ))
            .bearer_auth(token)
            .send()
            .await
            .expect("list runs");
        assert_eq!(resp.status(), 200);
        resp.json().await.expect("runs json")
    }

    async fn list_checks(&self, token: &str) -> Vec<CiCheckView> {
        let resp = self
            .http
            .get(format!(
                "{}/-/api/tree/{}/-/ci/checks",
                self.base, self.repo_path
            ))
            .bearer_auth(token)
            .send()
            .await
            .expect("list checks");
        assert_eq!(resp.status(), 200);
        resp.json().await.expect("checks json")
    }

    async fn set_admissions(
        &self,
        token: &str,
        enabled: bool,
        drain: bool,
        max_concurrent: Option<u32>,
    ) -> reqwest::Response {
        let mut body = json!({
            "admissions_enabled": enabled,
            "drain_cancel_inflight": drain,
        });
        if let Some(m) = max_concurrent {
            body["max_concurrent"] = json!(m);
        }
        self.http
            .put(format!("{}/-/api/ci/admissions", self.base))
            .bearer_auth(token)
            .json(&body)
            .send()
            .await
            .expect("set admissions")
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn m1_ci_ledger_end_to_end() {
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
    let clock = Arc::new(common::TestClock::default());
    let fake = Arc::new(FakeRunnerBackend::new());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let base = format!("http://{}", listener.local_addr().expect("addr"));

    let ci_config = CiDeploymentConfig {
        max_concurrent: 2,
        default_deadline_secs: 300,
        allowed_repos: vec!["acme/*".to_owned()],
        runner_image: Some(RUNNER_IMAGE.to_owned()),
        cuenv_pin: Some("v0.27.1".to_owned()),
        backend: CiBackendConfig::Disabled,
    };

    install_services(Services {
        forge_id: format!("ci-test-{nanos}"),
        git_host: Arc::new(NoopGitHost),
        public_url: base.clone(),
        extensions: extensions.clone(),
        clock: clock.clone(),
        owners: identity.owners(),
        readers: Readers::default(),
        participants: Readers::default(),
        resolver: identity.resolver.clone(),
        identity_limits: tartan_forge::IdentityLimits::default(),
        objects: store.clone(),
        state_dir: std::env::temp_dir().join(format!("tartan-ci-test-{nanos}")),
        ci_runner: fake.clone(),
        ci_config: Some(ci_config),
    })
    .expect("install services");
    extensions.set_available([]);

    let mut registry = Registry::new();
    register_actors(&mut registry);
    let actors = common::Actors::start(registry, "ciledger").await;

    let state = GatewayState {
        client: actors.client().clone(),
        access: identity.access(&base, Readers::default(), clock.clone()),
        webhook_secret: Arc::from(WEBHOOK_SECRET),
        registry: RegistryStore::new(store.clone()),
        tree: Arc::default(),
        web_dir: None,
        imports: Default::default(),
        ci_self_issuer: None,
        mirrors: Default::default(),
    };
    common::serve(listener, router(state));

    let owner_token = common::admin_token(
        actors.client(),
        &identity.owner,
        vec![TokenScope::Read, TokenScope::Write, TokenScope::Admin],
    )
    .await;
    let writer_token = common::admin_token(
        actors.client(),
        &identity.owner,
        vec![TokenScope::Read, TokenScope::Write],
    )
    .await;
    let reader_token =
        common::admin_token(actors.client(), &identity.owner, vec![TokenScope::Read]).await;

    let mut env = CiTestEnv {
        base,
        http: reqwest::Client::new(),
        client: actors.client().clone(),
        fake: fake.clone(),
        clock: clock.clone(),
        objects: store.clone(),
        owner_token,
        writer_token,
        reader_token,
        repo_id: String::new(),
        repo_path: String::new(),
        git_location: String::new(),
    };
    let (repo_id, repo_path, git_location) = env.create_repo("acme", "app").await;
    env.repo_id = repo_id;
    env.repo_path = repo_path;
    env.git_location = git_location;

    test_authorization_and_validation(&env).await;
    test_normal_pass_stored_report_and_events(&env).await;
    test_explicit_passed_no_work(&env).await;
    test_report_validation_failures(&env).await;
    test_task_failure_and_quota_error(&env).await;
    test_crash_during_dispatch_recovers_via_find_by_attempt(&env).await;
    test_duplicate_and_out_of_order_ref_events(&env).await;
    test_dropped_wake_cursor_reconciliation(&env).await;
    test_rerun_creates_new_attempt_and_cancels_prior(&env).await;
    test_cancellation_and_timeout(&env).await;
    test_stop_and_drain_admissions_switch(&env).await;
    test_stale_success_fencing_out_of_order_completion(&env).await;
    test_image_lane_quarantine_and_promotion(&env).await;

    // Final invariant: zero leaked/unreaped runner instances across all scenarios!
    assert!(
        env.fake.active_instances().is_empty(),
        "leaked runner instances: {:?}",
        env.fake.active_instances()
    );

    actors.shutdown().await;
}

async fn test_authorization_and_validation(env: &CiTestEnv) {
    // Reader cannot dispatch (403), writer cannot change global admissions (403).
    let r = env
        .dispatch_manual(
            &env.reader_token,
            json!({
                "project": "web",
                "pipeline": "ci",
                "ref_name": "refs/heads/auth-check",
                "head_sha": SHA_A,
                "no_base_reason": "manual",
            }),
        )
        .await;
    assert_eq!(r.status(), 403);

    let w_adm = env
        .set_admissions(&env.writer_token, false, false, None)
        .await;
    assert_eq!(w_adm.status(), 403);

    // Mutually exclusive base_sha vs no_base_reason enforced (both set or neither set -> 400).
    for bad in [
        json!({
            "project": "web",
            "pipeline": "ci",
            "ref_name": "refs/heads/main",
            "head_sha": SHA_A,
            "base_sha": SHA_B,
            "no_base_reason": "manual",
        }),
        json!({
            "project": "web",
            "pipeline": "ci",
            "ref_name": "refs/heads/main",
            "head_sha": SHA_A,
        }),
        json!({
            "project": "web",
            "pipeline": "ci",
            "ref_name": "refs/heads/main",
            "head_sha": "not-a-sha",
            "no_base_reason": "manual",
        }),
    ] {
        let resp = env.dispatch_manual(&env.writer_token, bad).await;
        assert_eq!(resp.status(), 400);
    }

    // Disallowed repo (outside allowed_repos `acme/*`) is refused with 403.
    let (_other_id, other_path, _) = env.create_repo("other", "blocked").await;
    let blocked = env
        .http
        .post(format!(
            "{}/-/api/tree/{other_path}/-/ci/dispatch",
            env.base
        ))
        .bearer_auth(&env.writer_token)
        .json(&json!({
            "project": "web",
            "pipeline": "ci",
            "ref_name": "refs/heads/main",
            "head_sha": SHA_A,
            "no_base_reason": "manual",
        }))
        .send()
        .await
        .expect("blocked dispatch");
    assert_eq!(blocked.status(), 403);
}

async fn test_normal_pass_stored_report_and_events(env: &CiTestEnv) {
    env.fake.push_script(FakeScript::Pass {
        tasks: vec![
            FakeTaskResult::passed("unit"),
            FakeTaskResult::passed("lint"),
        ],
    });

    // Dispatch with idempotency key (uppercase SHA normalized to lowercase).
    let body = json!({
        "project": "web",
        "project_root": "apps/web",
        "pipeline": "ci",
        "ref_name": "refs/heads/pass-branch",
        "head_sha": SHA_A.to_ascii_uppercase(),
        "base_sha": SHA_B,
        "idempotency_key": "idem-pass-1",
    });
    let resp1 = env.dispatch_manual(&env.writer_token, body.clone()).await;
    assert_eq!(resp1.status(), 201);
    let detail1: CiRunDetail = resp1.json().await.expect("detail1");
    assert_eq!(detail1.run.head_sha, SHA_A);
    assert_eq!(detail1.run.base_sha.as_deref(), Some(SHA_B));
    assert!(detail1.run.no_base_reason.is_none());
    assert_eq!(detail1.run.project_root, "apps/web");
    assert_eq!(detail1.run.runner_image, RUNNER_IMAGE);
    assert_eq!(detail1.run.cuenv_pin, "v0.27.1");

    // Repeating with the same idempotency_key returns 200 with the exact same run_id.
    let resp2 = env.dispatch_manual(&env.writer_token, body).await;
    assert_eq!(resp2.status(), 200);
    let detail2: CiRunDetail = resp2.json().await.expect("detail2");
    assert_eq!(detail1.run.run_id, detail2.run.run_id);

    // Reconcile twice: dispatch -> running, then observe -> passed + reap.
    env.reconcile(&env.repo_id, false).await;
    env.reconcile(&env.repo_id, false).await;

    // Reader can inspect run detail, runs list, and checks.
    let get_resp = env.get_run(&env.reader_token, &detail1.run.run_id).await;
    assert_eq!(get_resp.status(), 200);
    let done: CiRunDetail = get_resp.json().await.expect("done detail");
    assert_eq!(done.run.state, "passed");
    assert_eq!(done.attempts.len(), 1);
    assert_eq!(done.attempts[0].state, "passed");
    assert_eq!(done.attempts[0].exit_code, Some(0));
    let report_key = done.attempts[0]
        .report_object_key
        .as_deref()
        .expect("report stored in object store");
    assert_eq!(
        report_key,
        format!(
            "ci/reports/{}/{}/{}.json",
            env.repo_id, done.run.run_id, done.attempts[0].attempt_id
        )
    );
    let stored = env
        .objects
        .get(&object_store::path::Path::from(report_key))
        .await
        .expect("object exists")
        .bytes()
        .await
        .expect("bytes");
    assert!(!stored.is_empty());

    let checks = env.list_checks(&env.reader_token).await;
    let check = checks
        .iter()
        .find(|c| c.ref_name == "refs/heads/pass-branch")
        .expect("check present");
    assert_eq!(check.state, "passed");
    assert!(check.advisory, "CI checks must always be advisory");

    // Verify transactional events were appended.
    let events = ci_ledger_handle(&env.client, &env.repo_id, None)
        .expect("handle")
        .send(ReadEvents {
            after: 0,
            limit: 100,
        })
        .await
        .expect("events");
    let kinds: Vec<&str> = events.iter().map(|e| e.kind.as_str()).collect();
    assert!(kinds.contains(&"ci.run.created"), "{kinds:?}");
    assert!(kinds.contains(&"ci.attempt.dispatched"), "{kinds:?}");
    assert!(kinds.contains(&"ci.attempt.completed"), "{kinds:?}");
    assert!(kinds.contains(&"ci.check.updated"), "{kinds:?}");

    // Every change to the run is reported whole, for a build extension, and never with a lease
    // token: the last snapshot of this run is its passed outcome.
    let snapshots: Vec<_> = events
        .iter()
        .filter(|e| e.kind == "ci.run.updated" && e.data["run"]["run_id"] == done.run.run_id)
        .collect();
    let states: Vec<&str> = snapshots
        .iter()
        .filter_map(|e| e.data["run"]["state"].as_str())
        .collect();
    assert_eq!(states.first(), Some(&"queued"), "{states:?}");
    assert_eq!(states.last(), Some(&"passed"), "{states:?}");
    for snapshot in &snapshots {
        for attempt in snapshot.data["attempts"].as_array().expect("attempts") {
            assert!(attempt.get("lease_token").is_none(), "{attempt}");
        }
    }
}

async fn test_explicit_passed_no_work(env: &CiTestEnv) {
    env.fake.push_script(FakeScript::PassedNoWork);
    let resp = env
        .dispatch_manual(
            &env.writer_token,
            json!({
                "project": "web",
                "pipeline": "ci",
                "ref_name": "refs/heads/no-work-branch",
                "head_sha": SHA_A,
                "base_sha": SHA_B,
            }),
        )
        .await;
    assert_eq!(resp.status(), 201);
    let detail: CiRunDetail = resp.json().await.expect("detail");
    env.reconcile(&env.repo_id, false).await;
    env.reconcile(&env.repo_id, false).await;

    let done: CiRunDetail = env
        .get_run(&env.reader_token, &detail.run.run_id)
        .await
        .json()
        .await
        .expect("done");
    assert_eq!(done.run.state, "passed_no_work");
    let checks = env.list_checks(&env.reader_token).await;
    let check = checks
        .iter()
        .find(|c| c.ref_name == "refs/heads/no-work-branch")
        .expect("check");
    assert_eq!(check.state, "passed_no_work");
}

async fn test_report_validation_failures(env: &CiTestEnv) {
    let cases: Vec<(&str, FakeScript)> = vec![
        ("missing", FakeScript::MissingReport),
        ("corrupt", FakeScript::CorruptReport(b"{broken".to_vec())),
        ("oversized", FakeScript::OversizedReport),
        (
            "mismatched-sha",
            FakeScript::MismatchedReport {
                schema_version: None,
                sha: Some(SHA_D.to_owned()),
                project_name: None,
                pipeline: None,
                run_id: None,
                attempt_id: None,
            },
        ),
        (
            "mismatched-attempt",
            FakeScript::MismatchedReport {
                schema_version: None,
                sha: None,
                project_name: None,
                pipeline: None,
                run_id: None,
                attempt_id: Some("att_wrong".to_owned()),
            },
        ),
        (
            "contradictory-no-work-with-tasks",
            FakeScript::ContradictoryReport {
                status: Some("success".to_owned()),
                selection: "no_affected_tasks".to_owned(),
                no_base: None,
                tasks: vec![FakeTaskResult::passed("unit")],
            },
        ),
        (
            "contradictory-failed-task-on-exit-0",
            FakeScript::ContradictoryReport {
                status: Some("success".to_owned()),
                selection: "executed".to_owned(),
                no_base: None,
                tasks: vec![FakeTaskResult::failed("unit")],
            },
        ),
    ];

    for (label, script) in cases {
        env.fake.push_script(script);
        let ref_name = format!("refs/heads/invalid-{label}");
        let resp = env
            .dispatch_manual(
                &env.writer_token,
                json!({
                    "project": "web",
                    "pipeline": "ci",
                    "ref_name": ref_name,
                    "head_sha": SHA_A,
                    "base_sha": SHA_B,
                }),
            )
            .await;
        assert_eq!(resp.status(), 201, "{label}");
        let detail: CiRunDetail = resp.json().await.expect("detail");
        env.reconcile(&env.repo_id, false).await;
        env.reconcile(&env.repo_id, false).await;

        let done: CiRunDetail = env
            .get_run(&env.reader_token, &detail.run.run_id)
            .await
            .json()
            .await
            .expect("done");
        assert_eq!(done.run.state, "report_invalid", "case {label}");
        let checks = env.list_checks(&env.reader_token).await;
        let check = checks
            .iter()
            .find(|c| c.ref_name == ref_name)
            .expect("check");
        assert_eq!(check.state, "report_invalid", "check {label}");
    }
}

async fn test_task_failure_and_quota_error(env: &CiTestEnv) {
    // Non-zero exit -> failed.
    env.fake.push_script(FakeScript::TaskFailure {
        exit_code: 2,
        report_bytes: None,
    });
    let resp = env
        .dispatch_manual(
            &env.writer_token,
            json!({
                "project": "web",
                "pipeline": "ci",
                "ref_name": "refs/heads/fail-branch",
                "head_sha": SHA_A,
                "no_base_reason": "manual",
            }),
        )
        .await;
    let detail: CiRunDetail = resp.json().await.expect("detail");
    env.reconcile(&env.repo_id, false).await;
    env.reconcile(&env.repo_id, false).await;
    let done: CiRunDetail = env
        .get_run(&env.reader_token, &detail.run.run_id)
        .await
        .json()
        .await
        .expect("done");
    assert_eq!(done.run.state, "failed");
    assert_eq!(done.attempts[0].exit_code, Some(2));

    // Quota failure -> infra_error and no leaked instance.
    env.fake
        .push_script(FakeScript::QuotaFailure("tenant quota reached".into()));
    let resp = env
        .dispatch_manual(
            &env.writer_token,
            json!({
                "project": "web",
                "pipeline": "ci",
                "ref_name": "refs/heads/quota-branch",
                "head_sha": SHA_B,
                "no_base_reason": "manual",
            }),
        )
        .await;
    let detail: CiRunDetail = resp.json().await.expect("detail");
    env.reconcile(&env.repo_id, false).await;
    let done: CiRunDetail = env
        .get_run(&env.reader_token, &detail.run.run_id)
        .await
        .json()
        .await
        .expect("done");
    assert_eq!(done.run.state, "infra_error");
    assert!(
        done.attempts[0]
            .failure_reason
            .as_deref()
            .is_some_and(|r| r.contains("quota_exceeded"))
    );
}

async fn test_crash_during_dispatch_recovers_via_find_by_attempt(env: &CiTestEnv) {
    let creates_before = env.fake.create_calls().len();
    env.fake.push_script(FakeScript::AmbiguousCreate {
        inner: Box::new(FakeScript::Pass {
            tasks: vec![FakeTaskResult::passed("build")],
        }),
    });

    // Use schedule_reconcile: false so we deterministically inspect the persist-before-create
    // `dispatching` state right after the simulated ambiguous create failure.
    let reply = ci_ledger_handle(&env.client, &env.repo_id, None)
        .expect("ledger")
        .send(ManualDispatchCi {
            project: "web".into(),
            project_root: None,
            pipeline: "ci".into(),
            ref_name: "refs/heads/crash-recovery".into(),
            head_sha: SHA_A.into(),
            base_sha: Some(SHA_B.into()),
            no_base_reason: None,
            idempotency_key: None,
            deadline_secs: None,
            policy_revision: None,
            trust_tier: None,
            requested_by: "alice".into(),
            schedule_reconcile: false,
        })
        .await
        .expect("dispatch");
    let DispatchCiReply::Created(detail) = reply else {
        panic!("expected Created, got {reply:?}");
    };
    let attempt_id = detail.attempts[0].attempt_id.clone();

    // First reconcile commits persist-before-create (`dispatching`) then hits simulated transport
    // error after FakeRunnerBackend actually created the instance.
    env.reconcile(&env.repo_id, false).await;
    let mid: CiRunDetail = env
        .get_run(&env.reader_token, &detail.run.run_id)
        .await
        .json()
        .await
        .expect("mid");
    assert_eq!(mid.attempts[0].state, "dispatching");
    assert!(mid.attempts[0].instance_id.is_none());
    assert_eq!(env.fake.create_calls().len(), creates_before + 1);

    // Second reconcile MUST call `find_by_attempt`, attach the already-created instance WITHOUT
    // calling `create` a second time, observe pass, and reap it!
    env.reconcile(&env.repo_id, false).await;
    assert!(
        env.fake
            .find_by_attempt_calls()
            .iter()
            .any(|id| id == &attempt_id),
        "expected find_by_attempt({attempt_id})"
    );
    assert_eq!(
        env.fake.create_calls().len(),
        creates_before + 1,
        "must not duplicate create after ambiguous create"
    );

    let done: CiRunDetail = env
        .get_run(&env.reader_token, &detail.run.run_id)
        .await
        .json()
        .await
        .expect("done");
    assert_eq!(done.run.state, "passed");
    assert!(done.attempts[0].instance_id.is_some());
}

async fn test_duplicate_and_out_of_order_ref_events(env: &CiTestEnv) {
    let ledger = ci_ledger_handle(&env.client, &env.repo_id, None).expect("ledger");

    // Ingest newer push host_seq=10 (SHA_B) first.
    let run_newer = ledger
        .send(IngestRefUpdate {
            host_seq: 10,
            ref_name: "refs/heads/ooo-branch".into(),
            old_sha: SHA_A.into(),
            new_sha: SHA_B.into(),
            project_name: "web".into(),
            project_root: ".".into(),
            pipeline_name: "ci".into(),
        })
        .await
        .expect("ingest newer")
        .expect("run created");
    assert_eq!(run_newer.run.state, "queued");

    // Duplicate delivery of host_seq=10 is idempotent via dedupe_key.
    let dup = ledger
        .send(IngestRefUpdate {
            host_seq: 10,
            ref_name: "refs/heads/ooo-branch".into(),
            old_sha: SHA_A.into(),
            new_sha: SHA_B.into(),
            project_name: "web".into(),
            project_root: ".".into(),
            pipeline_name: "ci".into(),
        })
        .await
        .expect("dup")
        .expect("existing");
    assert_eq!(dup.run.run_id, run_newer.run.run_id);

    // Complete newer run so ci_checks is passed at SHA_B.
    env.fake.push_script(FakeScript::default());
    env.reconcile(&env.repo_id, false).await;
    env.reconcile(&env.repo_id, false).await;

    // Now deliver an out-of-order older push host_seq=5 (SHA_A).
    let run_older = ledger
        .send(IngestRefUpdate {
            host_seq: 5,
            ref_name: "refs/heads/ooo-branch".into(),
            old_sha: ZERO_SHA.into(),
            new_sha: SHA_A.into(),
            project_name: "web".into(),
            project_root: ".".into(),
            pipeline_name: "ci".into(),
        })
        .await
        .expect("ingest older")
        .expect("recorded superseded");
    assert_eq!(run_older.run.state, "superseded");
    assert!(run_older.attempts.is_empty());

    // ci_checks MUST remain at SHA_B (host_seq=10) and state="passed" — never regressed!
    let checks = env.list_checks(&env.reader_token).await;
    let check = checks
        .iter()
        .find(|c| c.ref_name == "refs/heads/ooo-branch")
        .expect("check");
    assert_eq!(check.head_sha, SHA_B);
    assert_eq!(check.head_seq, 10);
    assert_eq!(check.state, "passed");
}

async fn test_dropped_wake_cursor_reconciliation(env: &CiTestEnv) {
    // Record a ref event directly in Repo (even if fire-and-forget wake were dropped,
    // ReconcileCi sync_repo_events=true scans Repo::ReadEvents from last_repo_event_seq).
    let repo = repo_handle(&env.client, &env.repo_id, None).expect("repo handle");
    let event: RefEvent = serde_json::from_value(json!({
        "repo": env.git_location,
        "action": "create",
        "ref_type": "branch",
        "ref_name": "refs/heads/cursor-recovery",
        "old": ZERO_SHA,
        "new": SHA_C,
        "pusher": "alice",
        "_walgit": {
            "seq": "100",
            "entry_kind": "push",
        },
    }))
    .expect("ref event");
    let appended = repo
        .send(RecordRefEvents {
            events: vec![event],
        })
        .await
        .expect("record ref events must never be blocked by CI");
    assert!(appended >= 1);

    env.fake.push_script(FakeScript::default());
    // Explicit cursor reconciliation recovers missed push events idempotently.
    env.reconcile(&env.repo_id, true).await;
    env.reconcile(&env.repo_id, true).await;

    let runs = env.list_runs(&env.reader_token).await;
    let matching: Vec<&CiRunSummary> = runs
        .iter()
        .filter(|r| r.ref_name == "refs/heads/cursor-recovery")
        .collect();
    assert_eq!(
        matching.len(),
        1,
        "cursor reconciliation must be idempotent"
    );
    assert_eq!(matching[0].trigger_kind, "push");
    assert_eq!(matching[0].head_sha, SHA_C);
    assert!(matching[0].base_sha.is_none());
    assert_eq!(matching[0].no_base_reason.as_deref(), Some("new_ref"));
    assert_eq!(matching[0].state, "passed");
}

async fn test_rerun_creates_new_attempt_and_cancels_prior(env: &CiTestEnv) {
    env.fake.push_script(FakeScript::Hanging);
    let resp = env
        .dispatch_manual(
            &env.writer_token,
            json!({
                "project": "web",
                "pipeline": "ci",
                "ref_name": "refs/heads/rerun-branch",
                "head_sha": SHA_A,
                "base_sha": SHA_B,
            }),
        )
        .await;
    let created: CiRunDetail = resp.json().await.expect("created");
    // Dispatch attempt #1 -> running (hanging).
    env.reconcile(&env.repo_id, false).await;
    let running: CiRunDetail = env
        .get_run(&env.reader_token, &created.run.run_id)
        .await
        .json()
        .await
        .expect("running");
    assert_eq!(running.attempts[0].state, "running");
    let first_instance = running.attempts[0]
        .instance_id
        .clone()
        .expect("instance_id");

    // Rerun via HTTP -> cancels attempt #1 and creates attempt #2 on the SAME run_id/head_sha!
    env.fake.push_script(FakeScript::default());
    let rerun_resp = env
        .http
        .post(format!(
            "{}/-/api/tree/{}/-/ci/runs/{}/rerun",
            env.base, env.repo_path, created.run.run_id
        ))
        .bearer_auth(&env.writer_token)
        .send()
        .await
        .expect("rerun");
    assert_eq!(rerun_resp.status(), 200);
    let rerun_detail: CiRunDetail = rerun_resp.json().await.expect("rerun detail");
    assert_eq!(rerun_detail.run.run_id, created.run.run_id);
    assert_eq!(rerun_detail.run.head_sha, SHA_A);
    assert_eq!(rerun_detail.run.latest_attempt, 2);
    assert_eq!(rerun_detail.attempts.len(), 2);
    assert_eq!(rerun_detail.attempts[0].attempt_number, 2);
    assert_eq!(rerun_detail.attempts[1].attempt_number, 1);
    assert_eq!(rerun_detail.attempts[1].state, "cancelled");
    assert_eq!(
        rerun_detail.attempts[1].failure_reason.as_deref(),
        Some("superseded by rerun"),
        "reconcile_cancelling must preserve rerun cancellation reason"
    );
    assert!(env.fake.cancelled_instances().contains(&first_instance));
    assert!(env.fake.reaped_instances().contains(&first_instance));

    // Drive attempt #2 to completion.
    env.reconcile(&env.repo_id, false).await;
    env.reconcile(&env.repo_id, false).await;
    let done: CiRunDetail = env
        .get_run(&env.reader_token, &created.run.run_id)
        .await
        .json()
        .await
        .expect("done");
    assert_eq!(done.run.state, "passed");
    assert_eq!(done.attempts[0].attempt_number, 2);
    assert_eq!(done.attempts[0].state, "passed");

    // Rerun a completed run (no active schedule armed) and verify background reconciliation
    // automatically schedules and dispatches attempt #3 without calling manual `reconcile`!
    env.fake.push_script(FakeScript::default());
    let rerun3_resp = env
        .http
        .post(format!(
            "{}/-/api/tree/{}/-/ci/runs/{}/rerun",
            env.base, env.repo_path, created.run.run_id
        ))
        .bearer_auth(&env.writer_token)
        .send()
        .await
        .expect("rerun3");
    assert_eq!(rerun3_resp.status(), 200);
    let mut auto_dispatched = false;
    for _ in 0..40 {
        let cur: CiRunDetail = env
            .get_run(&env.reader_token, &created.run.run_id)
            .await
            .json()
            .await
            .expect("poll rerun3");
        if cur.attempts[0].attempt_number == 3 && cur.attempts[0].state != "queued" {
            auto_dispatched = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(
        auto_dispatched,
        "RerunCiRun must arm background reconciliation so attempt #3 leaves queued"
    );
    env.reconcile(&env.repo_id, false).await;
    let done3: CiRunDetail = env
        .get_run(&env.reader_token, &created.run.run_id)
        .await
        .json()
        .await
        .expect("done3");
    assert_eq!(done3.run.state, "passed");
    assert_eq!(done3.attempts[0].attempt_number, 3);
    assert_eq!(done3.attempts[0].state, "passed");
}

async fn test_cancellation_and_timeout(env: &CiTestEnv) {
    // 1. Explicit cancellation via HTTP.
    env.fake.push_script(FakeScript::Hanging);
    let resp = env
        .dispatch_manual(
            &env.writer_token,
            json!({
                "project": "web",
                "pipeline": "ci",
                "ref_name": "refs/heads/cancel-branch",
                "head_sha": SHA_A,
                "no_base_reason": "manual",
            }),
        )
        .await;
    let created: CiRunDetail = resp.json().await.expect("created");
    env.reconcile(&env.repo_id, false).await;
    let running: CiRunDetail = env
        .get_run(&env.reader_token, &created.run.run_id)
        .await
        .json()
        .await
        .expect("running");
    let inst_id = running.attempts[0].instance_id.clone().expect("inst");

    let cancel_resp = env
        .http
        .post(format!(
            "{}/-/api/tree/{}/-/ci/runs/{}/cancel",
            env.base, env.repo_path, created.run.run_id
        ))
        .bearer_auth(&env.writer_token)
        .json(&json!({"reason": "user requested stop"}))
        .send()
        .await
        .expect("cancel");
    assert_eq!(cancel_resp.status(), 200);
    let cancelled: CiRunDetail = cancel_resp.json().await.expect("cancelled");
    assert_eq!(cancelled.run.state, "cancelled");
    assert_eq!(
        cancelled.attempts[0].failure_reason.as_deref(),
        Some("user requested stop"),
        "cancel must preserve caller-provided reason"
    );
    assert_eq!(
        cancelled.attempts[0].summary.as_deref(),
        Some("user requested stop"),
    );
    let checks = env.list_checks(&env.reader_token).await;
    let cancel_check = checks
        .iter()
        .find(|c| c.ref_name == "refs/heads/cancel-branch")
        .expect("cancel check");
    assert_eq!(cancel_check.state, "cancelled");
    assert_eq!(cancel_check.summary.as_deref(), Some("user requested stop"));
    assert!(env.fake.cancelled_instances().contains(&inst_id));
    assert!(env.fake.reaped_instances().contains(&inst_id));

    // 2. Deadline timeout via TestClock advance.
    env.fake.push_script(FakeScript::Hanging);
    let resp = env
        .dispatch_manual(
            &env.writer_token,
            json!({
                "project": "web",
                "pipeline": "ci",
                "ref_name": "refs/heads/timeout-branch",
                "head_sha": SHA_B,
                "no_base_reason": "manual",
                "deadline_secs": 120,
            }),
        )
        .await;
    let created: CiRunDetail = resp.json().await.expect("created");
    env.reconcile(&env.repo_id, false).await;
    let running: CiRunDetail = env
        .get_run(&env.reader_token, &created.run.run_id)
        .await
        .json()
        .await
        .expect("running");
    assert_eq!(running.attempts[0].state, "running");
    let timeout_inst = running.attempts[0].instance_id.clone().expect("inst");

    env.clock.advance(Duration::from_secs(125));
    env.reconcile(&env.repo_id, false).await;

    let timed_out: CiRunDetail = env
        .get_run(&env.reader_token, &created.run.run_id)
        .await
        .json()
        .await
        .expect("timed_out");
    assert_eq!(timed_out.run.state, "timed_out");
    assert!(env.fake.cancelled_instances().contains(&timeout_inst));
    assert!(env.fake.reaped_instances().contains(&timeout_inst));
}

async fn test_stop_and_drain_admissions_switch(env: &CiTestEnv) {
    // Start a hanging run while admissions are enabled.
    env.fake.push_script(FakeScript::Hanging);
    let resp = env
        .dispatch_manual(
            &env.writer_token,
            json!({
                "project": "web",
                "pipeline": "ci",
                "ref_name": "refs/heads/drain-inflight",
                "head_sha": SHA_A,
                "no_base_reason": "manual",
            }),
        )
        .await;
    let inflight: CiRunDetail = resp.json().await.expect("inflight");
    env.reconcile(&env.repo_id, false).await;

    // Owner flips stop+drain switch -> cancels inflight attempt and blocks new admissions!
    let drain_resp = env
        .set_admissions(&env.owner_token, false, true, None)
        .await;
    assert_eq!(drain_resp.status(), 200);
    let status: CiAdmissionsStatus = drain_resp.json().await.expect("status");
    assert!(!status.admissions_enabled);
    assert!(status.drain_cancel_inflight);
    assert_eq!(status.active_slots, 0);

    let after_drain: CiRunDetail = env
        .get_run(&env.reader_token, &inflight.run.run_id)
        .await
        .json()
        .await
        .expect("after drain");
    assert_eq!(after_drain.run.state, "cancelled");
    assert_eq!(
        after_drain.attempts[0].failure_reason.as_deref(),
        Some("cancelled by forge admissions drain"),
        "admissions drain must preserve drain cancellation reason"
    );

    // Verify ci.admissions.changed event was appended on CiControl.
    let ctrl_events = ci_control_handle(&env.client)
        .expect("control")
        .send(ReadEvents {
            after: 0,
            limit: 50,
        })
        .await
        .expect("ctrl events");
    assert!(
        ctrl_events
            .iter()
            .any(|e| e.kind == "ci.admissions.changed"),
        "missing ci.admissions.changed event"
    );

    // Queue a new run while admissions are disabled -> MUST stay queued, not dispatched!
    let creates_before = env.fake.create_calls().len();
    env.fake.push_script(FakeScript::default());
    let queued_resp = env
        .dispatch_manual(
            &env.writer_token,
            json!({
                "project": "web",
                "pipeline": "ci",
                "ref_name": "refs/heads/paused-branch",
                "head_sha": SHA_B,
                "no_base_reason": "manual",
            }),
        )
        .await;
    let queued: CiRunDetail = queued_resp.json().await.expect("queued");
    env.reconcile(&env.repo_id, false).await;
    assert_eq!(env.fake.create_calls().len(), creates_before);
    let still_queued: CiRunDetail = env
        .get_run(&env.reader_token, &queued.run.run_id)
        .await
        .json()
        .await
        .expect("still queued");
    assert_eq!(still_queued.run.state, "queued");

    // Re-enable admissions -> queued run dispatches and passes!
    let resume = env
        .set_admissions(&env.owner_token, true, false, Some(2))
        .await;
    assert_eq!(resume.status(), 200);
    env.reconcile(&env.repo_id, false).await;
    env.reconcile(&env.repo_id, false).await;
    let resumed: CiRunDetail = env
        .get_run(&env.reader_token, &queued.run.run_id)
        .await
        .json()
        .await
        .expect("resumed");
    assert_eq!(resumed.run.state, "passed");
}

async fn test_stale_success_fencing_out_of_order_completion(env: &CiTestEnv) {
    let ledger = ci_ledger_handle(&env.client, &env.repo_id, None).expect("ledger");

    // Push head A (host_seq=200) -> hanging attempt A starts running.
    env.fake.script_for_head(SHA_A, FakeScript::Hanging);
    let run_a = ledger
        .send(IngestRefUpdate {
            host_seq: 200,
            ref_name: "refs/heads/fence-branch".into(),
            old_sha: ZERO_SHA.into(),
            new_sha: SHA_A.into(),
            project_name: "web".into(),
            project_root: ".".into(),
            pipeline_name: "ci".into(),
        })
        .await
        .expect("run_a")
        .expect("detail_a");
    let att_a = run_a.attempts[0].attempt_id.clone();
    env.reconcile(&env.repo_id, false).await;

    // Push newer head B (host_seq=201) -> ci_checks moves to SHA_B, hanging attempt B starts running.
    env.fake.script_for_head(SHA_B, FakeScript::Hanging);
    let run_b = ledger
        .send(IngestRefUpdate {
            host_seq: 201,
            ref_name: "refs/heads/fence-branch".into(),
            old_sha: SHA_A.into(),
            new_sha: SHA_B.into(),
            project_name: "web".into(),
            project_root: ".".into(),
            pipeline_name: "ci".into(),
        })
        .await
        .expect("run_b")
        .expect("detail_b");
    let att_b = run_b.attempts[0].attempt_id.clone();
    env.reconcile(&env.repo_id, false).await;

    // Now older attempt A completes with PASS while head B is still running!
    assert!(env.fake.complete_attempt(
        &att_a,
        FakeScript::Pass {
            tasks: vec![FakeTaskResult::passed("stale-pass")],
        },
    ));
    env.reconcile(&env.repo_id, false).await;

    // Run A records its real historical result (`passed`), BUT ci_checks MUST remain on SHA_B
    // in `running` state — superseded attempt A CANNOT green head B!
    let done_a: CiRunDetail = env
        .get_run(&env.reader_token, &run_a.run.run_id)
        .await
        .json()
        .await
        .expect("done_a");
    assert_eq!(done_a.run.state, "passed");

    let checks = env.list_checks(&env.reader_token).await;
    let check = checks
        .iter()
        .find(|c| c.ref_name == "refs/heads/fence-branch")
        .expect("fence check");
    assert_eq!(check.head_sha, SHA_B);
    assert_eq!(check.active_run_id, run_b.run.run_id);
    assert_eq!(
        check.state, "running",
        "stale success on SHA_A must NEVER green newer head SHA_B"
    );

    // Now head B completes with failure -> ci_checks reflects SHA_B failed and instance B is reaped!
    assert!(env.fake.complete_attempt(
        &att_b,
        FakeScript::TaskFailure {
            exit_code: 1,
            report_bytes: None,
        },
    ));
    env.reconcile(&env.repo_id, false).await;

    let checks = env.list_checks(&env.reader_token).await;
    let check = checks
        .iter()
        .find(|c| c.ref_name == "refs/heads/fence-branch")
        .expect("fence check");
    assert_eq!(check.head_sha, SHA_B);
    assert_eq!(check.state, "failed");
}

fn sha256_digest(bytes: &[u8]) -> String {
    use sha2::Digest as _;
    format!("sha256:{}", hex::encode(sha2::Sha256::digest(bytes)))
}

fn basic(secret: &str) -> String {
    use base64::Engine as _;
    format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(format!("tartan:{secret}"))
    )
}

/// Pushes a one-layer OCI image as `name:tag` with `revision` as its revision annotation; the
/// status of the manifest push, and the manifest's digest.
async fn push_image(
    env: &CiTestEnv,
    auth: &str,
    name: &str,
    tag: &str,
    revision: &str,
) -> (u16, String) {
    let config = br#"{"architecture":"amd64","os":"linux"}"#.to_vec();
    let layer = format!("layer for {name} at {revision}").into_bytes();
    for blob in [&config, &layer] {
        let response = env
            .http
            .post(format!(
                "{}/v2/{name}/blobs/uploads/?digest={}",
                env.base,
                sha256_digest(blob)
            ))
            .header("authorization", auth)
            .body(blob.clone())
            .send()
            .await
            .expect("blob upload");
        if response.status().as_u16() != 201 {
            return (response.status().as_u16(), String::new());
        }
    }
    let manifest = serde_json::to_vec(&json!({
        "schemaVersion": 2,
        "mediaType": "application/vnd.oci.image.manifest.v1+json",
        "config": {
            "mediaType": "application/vnd.oci.image.config.v1+json",
            "digest": sha256_digest(&config),
            "size": config.len(),
        },
        "layers": [{
            "mediaType": "application/vnd.oci.image.layer.v1.tar",
            "digest": sha256_digest(&layer),
            "size": layer.len(),
        }],
        "annotations": { "org.opencontainers.image.revision": revision },
    }))
    .expect("manifest");
    let digest = sha256_digest(&manifest);
    let response = env
        .http
        .put(format!("{}/v2/{name}/manifests/{tag}", env.base))
        .header("authorization", auth)
        .header("content-type", "application/vnd.oci.image.manifest.v1+json")
        .body(manifest)
        .send()
        .await
        .expect("manifest push");
    (response.status().as_u16(), digest)
}

async fn test_image_lane_quarantine_and_promotion(env: &CiTestEnv) {
    let ledger = ci_ledger_handle(&env.client, &env.repo_id, None).expect("ledger");
    env.fake.script_for_head(SHA_E, FakeScript::Hanging);
    let run = ledger
        .send(IngestRefUpdate {
            host_seq: 300,
            ref_name: "refs/heads/image-branch".into(),
            old_sha: ZERO_SHA.into(),
            new_sha: SHA_E.into(),
            project_name: "web".into(),
            project_root: ".".into(),
            pipeline_name: "ci".into(),
        })
        .await
        .expect("run")
        .expect("detail");
    let attempt = run.attempts[0].attempt_id.clone();
    env.reconcile(&env.repo_id, false).await;
    let request = env
        .fake
        .create_calls()
        .into_iter()
        .find(|r| r.attempt_id == attempt)
        .expect("the attempt was dispatched");
    let grant = basic(&tartan_forge::ci::registry::registry_grant(
        &attempt,
        &request.lease_token,
    ));
    let repo = &env.repo_path;

    // The grant logs in, and pushes to the attempt's quarantine image.
    let login = env
        .http
        .get(format!("{}/v2/", env.base))
        .header("authorization", &grant)
        .send()
        .await
        .expect("login");
    assert_eq!(login.status().as_u16(), 200);
    let quarantined = format!("{repo}/ci/{attempt}/tartan");
    let (status, digest) = push_image(env, &grant, &quarantined, SHA_E, SHA_E).await;
    assert_eq!(status, 201, "a grant pushes to its quarantine image");
    let wrong_revision = format!("{repo}/ci/{attempt}/other");
    let (status, _) = push_image(env, &grant, &wrong_revision, SHA_E, SHA_A).await;
    assert_eq!(status, 201);

    // Nowhere else: not a real image, not another attempt's quarantine.
    let (status, _) = push_image(env, &grant, &format!("{repo}/tartan"), SHA_E, SHA_E).await;
    assert_eq!(status, 403, "a grant never pushes outside its quarantine");
    let (status, _) = push_image(
        env,
        &grant,
        &format!("{repo}/ci/att_someoneelse/tartan"),
        SHA_E,
        SHA_E,
    )
    .await;
    assert_eq!(status, 403);
    // And people don't push to quarantine names.
    let (status, _) = push_image(
        env,
        &format!("Bearer {}", env.writer_token),
        &format!("{repo}/ci/{attempt}/tartan"),
        "manual",
        SHA_E,
    )
    .await;
    assert_eq!(status, 403, "only a grant pushes to ci/ images");

    // Nothing is promoted while the attempt runs.
    let pending = env
        .http
        .head(format!("{}/v2/{repo}/tartan/manifests/{SHA_E}", env.base))
        .bearer_auth(&env.reader_token)
        .send()
        .await
        .expect("head");
    assert_eq!(pending.status().as_u16(), 404);

    assert!(env.fake.complete_attempt(
        &attempt,
        FakeScript::Pass {
            tasks: vec![FakeTaskResult::passed("image")],
        },
    ));
    env.reconcile(&env.repo_id, false).await;

    // The passed attempt's image is promoted under the head commit; the one whose revision
    // annotation is another commit is not.
    let promoted = env
        .http
        .head(format!("{}/v2/{repo}/tartan/manifests/{SHA_E}", env.base))
        .bearer_auth(&env.reader_token)
        .send()
        .await
        .expect("head");
    assert_eq!(promoted.status().as_u16(), 200);
    assert_eq!(
        promoted
            .headers()
            .get("docker-content-digest")
            .and_then(|v| v.to_str().ok()),
        Some(digest.as_str())
    );
    let other = env
        .http
        .head(format!("{}/v2/{repo}/other/manifests/{SHA_E}", env.base))
        .bearer_auth(&env.reader_token)
        .send()
        .await
        .expect("head");
    assert_eq!(other.status().as_u16(), 404);

    // The grant ends with the attempt.
    let ended = env
        .http
        .get(format!("{}/v2/{quarantined}/tags/list", env.base))
        .header("authorization", &grant)
        .send()
        .await
        .expect("tags");
    assert_eq!(ended.status().as_u16(), 401);

    let events = repo_handle(&env.client, &env.repo_id, None)
        .expect("repo")
        .send(ReadEvents {
            after: 0,
            limit: 500,
        })
        .await
        .expect("events");
    assert!(
        events.iter().any(|e| e.kind == "registry.tag.updated"
            && e.data["name"] == "tartan"
            && e.data["tag"] == SHA_E
            && e.data["promoted_from"] == format!("{repo}/ci/{attempt}/tartan")),
        "the promotion is an event"
    );
}
