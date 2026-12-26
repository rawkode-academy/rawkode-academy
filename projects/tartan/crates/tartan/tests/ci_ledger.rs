//! End-to-end M1 CI ledger, control actor, fake runner backend, and HTTP gateway tests.
//!
//! Needs a Rivet engine binary: set `RIVET_ENGINE_BINARY_PATH` (see `scripts/e2e.sh`).

mod common;

use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use async_trait::async_trait;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use object_store::ObjectStoreExt as _;
use opentelemetry_sdk::metrics::{
    InMemoryMetricExporter, InMemoryMetricExporterBuilder, PeriodicReader, SdkMeterProvider,
    Temporality, data,
};
use rivetkit::Registry;
use serde_json::{Value, json};
use tartan::{GatewayState, RegistryStore, router};
use tartan_config::deployment::{CiBackendConfig, CiDeploymentConfig, Readers};
use tartan_forge::ci::{FakeRunnerBackend, FakeScript, FakeTaskResult};
use tartan_forge::{
    AcquireCiSlot, CiAdmissionsStatus, CiCheckView, CiRunDetail, CiRunSummary, DispatchCiReply,
    Extensions, GetCiAdmissions, GitBrowser, GitObjectReader, GitRepoAdmin, GitTreeReader,
    IngestRefUpdate, ManualDispatchCi, ReadEvents, ReconcileCi, RecordRefEvents, RefEvent,
    ReleaseCiSlot, Services, SlotAcquireResult, ci_control_handle, ci_ledger_handle,
    install_services, register_actors, repo_handle,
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

/// Commits with files: the others have none.
const SHA_SKIPS: &str = "1111111111111111111111111111111111111111";
const SHA_RENAMED: &str = "2222222222222222222222222222222222222222";

/// The files of [`SHA_SKIPS`] and [`SHA_RENAMED`]: a project whose pipeline has a name the forge
/// doesn't run, and the same one renamed, beside a new pipeline that deploys `main`.
fn file_at(rev: &str, path: &str) -> Option<String> {
    let pipeline = match rev {
        SHA_SKIPS => "checkApply",
        SHA_RENAMED => "check-apply",
        _ => return None,
    };
    let added = match rev {
        SHA_RENAMED => {
            "ci: pipelines: deploy: when: {branch: [\"main\"], manual: true}\nci: pipelines: branches: when: branch: [\"work\"]\n"
        }
        _ => "",
    };
    match path {
        "cue.mod/module.cue" => {
            Some("module: \"example.test/app@v0\"\nlanguage: version: \"v0.18.0\"\n".to_owned())
        }
        "env.cue" => Some(format!(
            "package cuenv\nname: \"app\"\nci: providers: [\"tartan\"]\nci: pipelines: \"{pipeline}\": when: manual: true\n{added}"
        )),
        _ => None,
    }
}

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
        rev: &str,
        path: &str,
    ) -> Result<Option<Vec<tartan_config::DirEntry>>> {
        let entry = |name: &str, is_dir| tartan_config::DirEntry {
            name: name.to_owned(),
            is_dir,
        };
        Ok(match (rev, path) {
            (SHA_SKIPS | SHA_RENAMED, "") => {
                Some(vec![entry("cue.mod", true), entry("env.cue", false)])
            }
            (SHA_SKIPS | SHA_RENAMED, "cue.mod") => Some(vec![entry("module.cue", false)]),
            _ => None,
        })
    }

    async fn read_file(
        &self,
        _owner: &str,
        _name: &str,
        rev: &str,
        path: &str,
    ) -> Result<Option<Vec<u8>>> {
        Ok(file_at(rev, path).map(String::into_bytes))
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
        self.list_checks_where(token, "limit=200").await
    }

    async fn list_checks_where(&self, token: &str, query: &str) -> Vec<CiCheckView> {
        let resp = self
            .http
            .get(format!(
                "{}/-/api/tree/{}/-/ci/checks?{query}",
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
    // Before anything measures: the forge's instruments are bound to the first meter they find.
    let exported = InMemoryMetricExporterBuilder::new()
        .with_temporality(Temporality::Delta)
        .build();
    let meters = SdkMeterProvider::builder()
        .with_reader(PeriodicReader::builder(exported.clone()).build())
        .build();
    opentelemetry::global::set_meter_provider(meters.clone());
    let store: Arc<dyn object_store::ObjectStore> = Arc::new(object_store::memory::InMemory::new());
    let extensions = Arc::new(Extensions::new(
        tartan_extensions::ExtensionRuntime::new().expect("runtime"),
        store.clone(),
    ));
    let identity = common::IdentityWorld::start().await;
    let clock = Arc::new(common::TestClock::default());
    // Exercise manual, automatic and recovery paths with a misleading telemetry label.
    let fake = Arc::new(FakeRunnerBackend::new().with_name("disabled"));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let base = format!("http://{}", listener.local_addr().expect("addr"));

    let ci_config = CiDeploymentConfig {
        max_concurrent: 2,
        default_deadline_secs: 300,
        allowed_repos: vec!["*".to_owned()],
        runner_image: Some(RUNNER_IMAGE.to_owned()),
        cuenv_pin: Some("v0.27.1".to_owned()),
        backend: CiBackendConfig::Disabled,
    };

    install_services(Services {
        inventory_repository: None,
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
        branch_updater: Arc::new(tartan_forge::NoBranchUpdates),
        remotes: Arc::new(tartan_forge::NoRemotes),
        ci_runner: fake.clone(),
        ci_config: Some(ci_config),
    })
    .expect("install services");
    extensions.set_available([]);

    let mut registry = Registry::new();
    register_actors(&mut registry);
    let mut actors = common::Actors::start(registry, "ciledger").await;

    let state = GatewayState {
        client: actors.client().clone(),
        access: identity.access(&base, Readers::default(), clock.clone()),
        webhook_secret: Arc::from(WEBHOOK_SECRET),
        files: tartan::extension_files::ExtensionFiles::new(store.clone()),
        registry: RegistryStore::new(store.clone()),
        tree: Arc::default(),
        web_dir: None,
        imports: Default::default(),
        ci_self_issuer: None,
        ci_job_signer: Some(common::job_signer(&base, clock.clone())),
        refused_crawlers: std::sync::Arc::default(),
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
    test_task_failure(&env).await;
    test_waits_for_a_machine(&env).await;
    test_crash_during_dispatch_recovers_via_find_by_attempt(&env, &mut actors).await;
    test_duplicate_and_out_of_order_ref_events(&env).await;
    test_dropped_wake_cursor_reconciliation(&env).await;
    test_branches_are_compared_with_main(&env).await;
    test_outdated_branch_runs_are_cancelled(&env).await;
    test_rerun_creates_new_attempt_and_cancels_prior(&env).await;
    test_cancellation_and_timeout(&env).await;
    test_skipped_pipelines_fail_a_check(&env).await;
    test_repositories_take_turns(&env).await;
    test_slots_are_measured(&env, &meters, &exported).await;
    test_stop_and_drain_admissions_switch(&env).await;
    test_stale_success_fencing_out_of_order_completion(&env).await;
    test_image_lane_quarantine_and_promotion(&env).await;
    check_automatic_reconcile(&env).await;
    test_jobs_get_a_signed_identity(&env).await;
    test_security_and_failover_hardening(&env, &mut actors).await;
    // Filling 256 MiB takes three minutes: `TARTAN_TEST_FULL_LEDGER=1` runs it.
    if std::env::var_os("TARTAN_TEST_FULL_LEDGER").is_some() {
        test_a_full_ledger_makes_room_for_itself(&env, &mut actors).await;
    }

    // Final invariant: zero leaked/unreaped runner instances across all scenarios!
    assert!(
        env.fake.active_instances().is_empty(),
        "leaked runner instances: {:?}",
        env.fake.active_instances()
    );

    actors.shutdown().await;
}

async fn check_automatic_reconcile(env: &CiTestEnv) {
    let head = "ab".repeat(20);
    env.fake.script_for_head(&head, FakeScript::default());
    let ledger = ci_ledger_handle(&env.client, &env.repo_id, None).expect("ledger");
    let reply = ledger
        .send(ManualDispatchCi {
            project: "web".into(),
            project_root: None,
            pipeline: "ci".into(),
            ref_name: "refs/heads/automatic".into(),
            head_sha: head,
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
        panic!("expected a new run");
    };
    // Only drive the initial dispatch. Poll read-only status for longer
    // than both the standard (5 s) and retry (30 s) reconciliation periods.
    let previous_creates = env.fake.create_calls().len();
    // Stop the actor at the post-dispatch query. Its restart has to recover
    // from the durable attempt even though this pass failed.
    tartan_forge::faults::arm(&env.repo_id, "ci_work_query");
    let first = ledger
        .send(ReconcileCi {
            sync_repo_events: false,
        })
        .await;
    assert!(first.is_err(), "the query failure must be surfaced");
    assert!(tartan_forge::faults::armed().is_empty());
    assert_eq!(env.fake.create_calls().len(), previous_creates + 1);
    let start = std::time::Instant::now();
    loop {
        let current: CiRunDetail = env
            .get_run(&env.writer_token, &detail.run.run_id)
            .await
            .json()
            .await
            .expect("status");
        if current.run.state == "passed" {
            assert_eq!(env.fake.create_calls().len(), previous_creates + 1);
            return;
        }
        assert!(
            start.elapsed() < Duration::from_secs(50),
            "without another push or manual reconcile the run remained {}",
            current.run.state
        );
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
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

    // Runs are for members (writers); a reader sees checks only.
    let refused = env.get_run(&env.reader_token, &detail1.run.run_id).await;
    assert_eq!(refused.status(), 403, "a reader may not read a run");
    let refused = env
        .http
        .get(format!(
            "{}/-/api/tree/{}/-/ci/runs",
            env.base, env.repo_path
        ))
        .bearer_auth(&env.reader_token)
        .send()
        .await
        .expect("list runs");
    assert_eq!(refused.status(), 403, "a reader may not list runs");
    let get_resp = env.get_run(&env.writer_token, &detail1.run.run_id).await;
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
        .get_run(&env.writer_token, &detail.run.run_id)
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

    // A repository collects a check for every ref: the list has a limit, newest first.
    let newest = env.list_checks_where(&env.reader_token, "limit=1").await;
    assert_eq!(newest.len(), 1);
    assert_eq!(newest[0].ref_name, "refs/heads/no-work-branch");
    let of_commit = env
        .list_checks_where(&env.reader_token, &format!("head_sha={SHA_A}"))
        .await;
    assert!(of_commit.iter().any(|c| c.ref_name == check.ref_name));
    assert!(of_commit.iter().all(|c| c.head_sha == SHA_A));
    assert_eq!(
        env.list_checks_where(&env.reader_token, &format!("head_sha={}", "9".repeat(40)))
            .await
            .len(),
        0
    );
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
            .get_run(&env.writer_token, &detail.run.run_id)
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

async fn test_task_failure(env: &CiTestEnv) {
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
        .get_run(&env.writer_token, &detail.run.run_id)
        .await
        .json()
        .await
        .expect("done");
    assert_eq!(done.run.state, "failed");
    assert_eq!(done.attempts[0].exit_code, Some(2));
}

/// When the runner backend has no machine, the queue waits, in its order, and asks again later.
async fn test_waits_for_a_machine(env: &CiTestEnv) {
    let creates = || env.fake.create_calls().len();
    let state = async |run_id: &str| {
        let detail: CiRunDetail = env
            .get_run(&env.writer_token, run_id)
            .await
            .json()
            .await
            .expect("run");
        assert_eq!(detail.attempts.len(), 1, "the same attempt all along");
        (detail.run.state, detail.attempts[0].summary.clone())
    };
    let before = creates();
    for _ in 0..2 {
        env.fake
            .push_script(FakeScript::QuotaFailure("instance limit".into()));
    }
    let mut runs = Vec::new();
    for branch in [
        "refs/heads/no-machine-1",
        "refs/heads/no-machine-2",
        "refs/heads/no-machine-3",
        "refs/heads/no-machine-4",
    ] {
        // Started by the test's own reconciles, so that all are queued at the first refusal.
        let reply = ci_ledger_handle(&env.client, &env.repo_id, None)
            .expect("ledger")
            .send(ManualDispatchCi {
                project: "web".into(),
                project_root: None,
                pipeline: "ci".into(),
                ref_name: branch.into(),
                head_sha: SHA_B.into(),
                base_sha: None,
                no_base_reason: Some("manual".into()),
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
            panic!("not queued: {reply:?}");
        };
        runs.push(detail.run.run_id);
    }

    env.reconcile(&env.repo_id, false).await;
    assert_eq!(creates(), before + 1, "one refusal answers for the queue");
    let (first, reason) = state(&runs[0]).await;
    assert_eq!(first, "queued");
    assert_eq!(
        reason.as_deref(),
        Some("waiting for a machine: instance limit")
    );
    assert_eq!(state(&runs[1]).await.0, "queued");
    let check = env
        .list_checks(&env.reader_token)
        .await
        .into_iter()
        .find(|check| check.ref_name == "refs/heads/no-machine-1")
        .expect("check");
    assert_eq!(check.state, "queued");
    let slots: CiAdmissionsStatus = ci_control_handle(&env.client)
        .expect("control")
        .send(GetCiAdmissions {})
        .await
        .expect("admissions");
    assert_eq!(slots.active_slots, 0, "a waiting attempt holds no slot");

    // Not asked again at once, then refused once more.
    env.reconcile(&env.repo_id, false).await;
    assert_eq!(creates(), before + 1);
    env.clock.advance(Duration::from_secs(31));
    env.reconcile(&env.repo_id, false).await;
    assert_eq!(creates(), before + 2);
    assert_eq!(state(&runs[0]).await.0, "queued");

    // None for two hours: the first one fails, and so does the next, which waited as long.
    for _ in 0..2 {
        env.fake
            .push_script(FakeScript::QuotaFailure("instance limit".into()));
    }
    env.clock.advance(Duration::from_secs(2 * 60 * 60));
    env.reconcile(&env.repo_id, false).await;
    let failed: CiRunDetail = env
        .get_run(&env.writer_token, &runs[0])
        .await
        .json()
        .await
        .expect("run");
    assert_eq!(failed.run.state, "infra_error");
    assert_eq!(
        failed.attempts[0].failure_reason.as_deref(),
        Some("quota_exceeded: no machine for 2 hours: instance limit")
    );
    assert_eq!(state(&runs[1]).await.0, "queued");
    env.clock.advance(Duration::from_secs(31));
    env.reconcile(&env.repo_id, false).await;
    assert_eq!(state(&runs[1]).await.0, "infra_error");

    // There are machines again: the others run, in their order.
    env.clock.advance(Duration::from_secs(31));
    for _ in 0..4 {
        env.reconcile(&env.repo_id, false).await;
    }
    for run in &runs[2..] {
        assert_eq!(state(run).await.0, "passed");
    }
    let started: Vec<String> = env.fake.create_calls()[before..]
        .iter()
        .map(|call| call.run_id.clone())
        .collect();
    assert_eq!(
        started,
        [0, 0, 0, 1, 2, 3].map(|run: usize| runs[run].clone())
    );
}

async fn test_crash_during_dispatch_recovers_via_find_by_attempt(
    env: &CiTestEnv,
    actors: &mut common::Actors,
) {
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
        .get_run(&env.writer_token, &detail.run.run_id)
        .await
        .json()
        .await
        .expect("mid");
    assert_eq!(mid.attempts[0].state, "dispatching");
    assert!(mid.attempts[0].instance_id.is_none());
    assert_eq!(env.fake.create_calls().len(), creates_before + 1);

    // Restart between the ambiguous create and its observation. There is
    // no in-memory marker to tell the new ledger which machine to attach.
    let mut registry = Registry::new();
    register_actors(&mut registry);
    actors.restart(registry).await;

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

    env.reconcile(&env.repo_id, false).await;
    let events = ci_ledger_handle(&env.client, &env.repo_id, None)
        .expect("ledger")
        .send(tartan_forge::ReadRecentEvents {
            before: None,
            limit: 100,
        })
        .await
        .expect("events");
    assert_eq!(
        events
            .iter()
            .filter(|e| e.kind == "ci.attempt.completed" && e.data["attempt_id"] == attempt_id)
            .count(),
        1
    );
    assert_eq!(env.fake.create_calls().len(), creates_before + 1);

    let done: CiRunDetail = env
        .get_run(&env.writer_token, &detail.run.run_id)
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
            inputs: Default::default(),
            environment: None,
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
            inputs: Default::default(),
            environment: None,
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
            inputs: Default::default(),
            environment: None,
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

    let runs = env.list_runs(&env.writer_token).await;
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
    assert_eq!(matching[0].no_base_reason.as_deref(), Some("never_tested"));
    assert_eq!(matching[0].state, "passed");
}

async fn test_branches_are_compared_with_main(env: &CiTestEnv) {
    let ledger = ci_ledger_handle(&env.client, &env.repo_id, None).expect("ledger");
    let push = async |host_seq, ref_name: &str, old_sha: &str, new_sha: &str| {
        ledger
            .send(IngestRefUpdate {
                host_seq,
                ref_name: ref_name.into(),
                old_sha: old_sha.into(),
                new_sha: new_sha.into(),
                project_name: "web".into(),
                project_root: ".".into(),
                pipeline_name: "ci".into(),
                inputs: Default::default(),
                environment: None,
            })
            .await
            .expect("ingest")
            .expect("run")
            .run
    };
    let settle = async || {
        for _ in 0..4 {
            env.reconcile(&env.repo_id, false).await;
        }
    };
    // A branch pushed before main was ever tested has nothing to be compared with.
    let early = push(299, "refs/heads/before-main", ZERO_SHA, SHA_E).await;
    assert_eq!(early.no_base_reason.as_deref(), Some("never_tested"));
    let main = push(300, "refs/heads/main", SHA_C, SHA_B).await;
    assert_eq!(main.no_base_reason.as_deref(), Some("never_tested"));
    settle().await;

    // Main, tags and branches, new or pushed to again, are all compared with the commit of main
    // that a machine tested last, and name the run that did.
    let tested_by = main.run_id;
    for (seq, ref_name, old, new) in [
        (301, "refs/heads/main", SHA_B, SHA_C),
        (302, "refs/tags/v1", ZERO_SHA, SHA_A),
        (303, "refs/heads/against-main", ZERO_SHA, SHA_A),
        (304, "refs/heads/against-main", SHA_A, SHA_D),
    ] {
        env.fake.push_script(if new == SHA_C {
            FakeScript::TaskFailure {
                exit_code: 1,
                report_bytes: None,
            }
        } else {
            FakeScript::default()
        });
        let run = push(seq, ref_name, old, new).await;
        assert_eq!(run.base_sha.as_deref(), Some(SHA_B), "{ref_name}");
        assert_eq!(run.base_run_id.as_deref(), Some(tested_by.as_str()));
        assert_eq!(run.no_base_reason, None);
        settle().await;
    }

    // The commit 301 broke main, so a branch from it is compared with the one before: what broke
    // main shows on the branch too. The next one that passes takes over.
    let fixed = push(305, "refs/heads/main", SHA_C, SHA_E).await;
    assert_eq!(fixed.base_sha.as_deref(), Some(SHA_B));
    settle().await;
    // One that found nothing to run tested nothing, so it doesn't.
    env.fake.push_script(FakeScript::PassedNoWork);
    push(306, "refs/heads/main", SHA_E, SHA_D).await;
    settle().await;
    let run = push(307, "refs/heads/against-main", SHA_D, SHA_A).await;
    assert_eq!(run.base_sha.as_deref(), Some(SHA_E));
    assert_eq!(run.base_run_id.as_deref(), Some(fixed.run_id.as_str()));
    settle().await;
}

async fn test_outdated_branch_runs_are_cancelled(env: &CiTestEnv) {
    let repo = repo_handle(&env.client, &env.repo_id, None).expect("repo handle");
    let moved = async |seq: u32, action: &str, old: &str, new: &str| {
        let event: RefEvent = serde_json::from_value(json!({
            "repo": env.git_location, "action": action, "ref_type": "branch",
            "ref_name": "refs/heads/short-lived", "old": old, "new": new, "pusher": "alice",
            "_walgit": {"seq": seq.to_string(), "entry_kind": "push"},
        }))
        .expect("ref event");
        repo.send(RecordRefEvents {
            events: vec![event],
        })
        .await
        .expect("recorded");
        env.reconcile(&env.repo_id, true).await;
        env.reconcile(&env.repo_id, true).await;
        let mut runs = env.list_runs(&env.writer_token).await;
        runs.retain(|run| run.ref_name == "refs/heads/short-lived");
        runs.sort_by_key(|run| run.host_seq);
        runs.into_iter().map(|run| run.state).collect::<Vec<_>>()
    };
    let (first, second) = ("1d".repeat(20), "2e".repeat(20));
    env.fake.script_for_head(&first, FakeScript::Hanging);
    env.fake.script_for_head(&second, FakeScript::Hanging);
    assert_eq!(moved(1000, "create", ZERO_SHA, &first).await, ["running"]);
    assert_eq!(
        moved(1001, "update", &first, &second).await,
        ["cancelled", "running"]
    );
    assert_eq!(
        moved(1002, "delete", &second, ZERO_SHA).await,
        ["cancelled", "cancelled"]
    );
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
        .get_run(&env.writer_token, &created.run.run_id)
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
        .get_run(&env.writer_token, &created.run.run_id)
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
            .get_run(&env.writer_token, &created.run.run_id)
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
        .get_run(&env.writer_token, &created.run.run_id)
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
        .get_run(&env.writer_token, &created.run.run_id)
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
        .get_run(&env.writer_token, &created.run.run_id)
        .await
        .json()
        .await
        .expect("running");
    assert_eq!(running.attempts[0].state, "running");
    let timeout_inst = running.attempts[0].instance_id.clone().expect("inst");

    env.clock.advance(Duration::from_secs(125));
    env.reconcile(&env.repo_id, false).await;

    let timed_out: CiRunDetail = env
        .get_run(&env.writer_token, &created.run.run_id)
        .await
        .json()
        .await
        .expect("timed_out");
    assert_eq!(timed_out.run.state, "timed_out");
    assert!(env.fake.cancelled_instances().contains(&timeout_inst));
    assert!(env.fake.reaped_instances().contains(&timeout_inst));
}

/// A free slot goes to the repository that has waited longest, however many builds another one has
/// queued, and one that stops asking keeps a slot free only for a while.
async fn test_skipped_pipelines_fail_a_check(env: &CiTestEnv) {
    let (repo_id, repo_path, git_location) = env.create_repo("acme", "skips").await;
    let repo = repo_handle(&env.client, &repo_id, None).expect("repo handle");
    let push = async |seq: &str, old: &str, new: &str| {
        let event: RefEvent = serde_json::from_value(json!({
            "repo": git_location,
            "action": if old == ZERO_SHA { "create" } else { "update" },
            "ref_type": "branch",
            "ref_name": "refs/heads/main",
            "old": old,
            "new": new,
            "pusher": "alice",
            "_walgit": { "seq": seq, "entry_kind": "push" },
        }))
        .expect("ref event");
        repo.send(RecordRefEvents {
            events: vec![event],
        })
        .await
        .expect("record");
        // The projects are found after the push, and not by the ledger.
        for _ in 0..200 {
            let events = repo
                .send(ReadEvents {
                    after: 0,
                    limit: 500,
                })
                .await
                .expect("events");
            if events
                .iter()
                .any(|e| e.kind == "projects.indexed" && e.data["sha"] == new)
            {
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("the projects at {new} were not found");
    };
    let checks = async || -> Vec<CiCheckView> {
        let resp = env
            .http
            .get(format!("{}/-/api/tree/{repo_path}/-/ci/checks", env.base))
            .bearer_auth(&env.reader_token)
            .send()
            .await
            .expect("list checks");
        resp.json().await.expect("checks json")
    };

    push("1", ZERO_SHA, SHA_SKIPS).await;
    env.reconcile(&repo_id, true).await;
    env.reconcile(&repo_id, true).await;
    let found = checks().await;
    let skipped: Vec<_> = found
        .iter()
        .filter(|c| c.pipeline_name == "checkApply")
        .collect();
    let [check] = skipped.as_slice() else {
        panic!("{found:?}");
    };
    assert_eq!(check.state, "failed");
    assert_eq!(check.project_name, "app");
    assert_eq!(check.head_sha, SHA_SKIPS);
    assert_eq!(check.ref_name, "refs/heads/main");
    let summary = check.summary.as_deref().unwrap_or_default();
    assert!(
        summary.contains("\"checkApply\"") && summary.contains("lower-case letters"),
        "{summary}"
    );

    // Once it has a name the forge accepts, the new commit has no such check.
    push("2", SHA_SKIPS, SHA_RENAMED).await;
    env.reconcile(&repo_id, true).await;
    env.reconcile(&repo_id, true).await;
    let found = checks().await;
    assert!(
        found
            .iter()
            .all(|c| c.pipeline_name != "checkApply" || c.head_sha == SHA_SKIPS),
        "{found:?}"
    );

    // The commit that adds a pipeline for main also starts it, once, and none of the others.
    let started: Vec<_> = found
        .iter()
        .filter(|c| c.head_sha == SHA_RENAMED)
        .map(|c| (c.pipeline_name.as_str(), c.active_attempt_number))
        .collect();
    assert_eq!(started, [("deploy", 1)], "{found:?}");
}

async fn test_repositories_take_turns(env: &CiTestEnv) {
    let limit = async |max: u32| {
        let reply = env
            .set_admissions(&env.owner_token, true, false, Some(max))
            .await;
        assert_eq!(reply.status(), 200);
    };
    limit(1).await;
    let (other_id, _, _) = env.create_repo("acme", "waiting").await;
    let queue = async |repo_id: &str, branch: String| {
        let reply = ci_ledger_handle(&env.client, repo_id, None)
            .expect("ledger")
            .send(ManualDispatchCi {
                project: "web".into(),
                project_root: None,
                pipeline: "ci".into(),
                ref_name: branch,
                head_sha: SHA_C.into(),
                base_sha: None,
                no_base_reason: Some("manual".into()),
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
            panic!("not queued: {reply:?}");
        };
        detail.run.run_id
    };
    let before = env.fake.create_calls().len();
    let mut busy = Vec::new();
    for n in 1..=4 {
        busy.push(queue(&env.repo_id, format!("refs/heads/turns-{n}")).await);
    }
    let waiting = [
        queue(&other_id, "refs/heads/turns-1".into()).await,
        queue(&other_id, "refs/heads/turns-2".into()).await,
    ];
    // The busy repository asks first every time, as it does when one of its builds ends.
    for _ in 0..16 {
        for repo_id in [&env.repo_id, &other_id] {
            env.reconcile(repo_id, false).await;
            env.clock.advance(Duration::from_secs(1));
        }
    }
    let started: Vec<String> = env.fake.create_calls()[before..]
        .iter()
        .map(|call| call.run_id.clone())
        .collect();
    assert_eq!(
        started,
        [
            &busy[0],
            &busy[1],
            &waiting[0],
            &busy[2],
            &waiting[1],
            &busy[3]
        ]
        .map(Clone::clone)
    );

    let control = ci_control_handle(&env.client).expect("control");
    let ask = async |repo_id: &str, attempt: &str| {
        let reply = control
            .send(AcquireCiSlot {
                repo_id: repo_id.into(),
                run_id: format!("run_{attempt}"),
                attempt_id: format!("att_{attempt}"),
                lease_token: format!("lease_{attempt}"),
                lease_ttl_ms: 300_000,
                pool: None,
            })
            .await
            .expect("ask for a slot");
        matches!(reply, SlotAcquireResult::Acquired { .. })
    };
    let release = async |attempt: &str| {
        control
            .send(ReleaseCiSlot {
                lease_token: format!("lease_{attempt}"),
            })
            .await
            .expect("release");
    };
    assert!(ask("holder", "a").await);
    assert!(!ask("slow", "b").await);
    env.clock.advance(Duration::from_secs(1));
    assert!(!ask("holder", "c").await);
    release("a").await;
    assert!(!ask("holder", "c").await, "the slot is for the other one");
    env.clock.advance(Duration::from_secs(31));
    assert!(ask("holder", "c").await, "which has stopped asking");
    env.clock.advance(Duration::from_secs(1));
    assert!(!ask("holder", "d").await);
    assert!(!ask("slow", "b").await);
    release("c").await;
    assert!(!ask("holder", "d").await, "but it has kept its place");
    assert!(ask("slow", "b").await);
    release("b").await;
    assert!(ask("holder", "d").await);
    release("d").await;

    limit(3).await;
    for attempt in ["e", "f"] {
        assert!(ask("long", attempt).await);
    }
    assert!(ask("short", "g").await);
    assert!(!ask("long", "h").await);
    env.clock.advance(Duration::from_secs(1));
    assert!(!ask("short", "i").await);
    release("g").await;
    assert!(!ask("long", "h").await, "it has two builds running");
    assert!(ask("short", "i").await, "though it has waited less");
    release("e").await;
    assert!(ask("long", "h").await, "nobody else waits");
    for attempt in ["f", "h", "i"] {
        release(attempt).await;
    }
    limit(2).await;
}

/// Slots in use are counted at each grant and at nothing else, and the limit whenever somebody asks
/// or changes it.
async fn test_slots_are_measured(
    env: &CiTestEnv,
    meters: &SdkMeterProvider,
    exported: &InMemoryMetricExporter,
) {
    // The count of grants and the most slots in use, and the limit, since the last call.
    let measured = || {
        meters.force_flush().expect("flush");
        let exports = exported.get_finished_metrics().expect("metrics");
        exported.reset();
        let (mut grants, mut limit) = ((0, None), None);
        for metric in exports
            .iter()
            .flat_map(|export| &export.scope_metrics)
            .flat_map(|scope| &scope.metrics)
        {
            let any = metric.data.as_any();
            match metric.name.as_ref() {
                "tartan.ci.slots.at_grant" => {
                    let histogram = any.downcast_ref::<data::Histogram<u64>>();
                    for point in &histogram.expect("histogram").data_points {
                        grants = (grants.0 + point.count, grants.1.max(point.max));
                    }
                }
                "tartan.ci.slots.limit" => {
                    let gauge = any.downcast_ref::<data::Gauge<u64>>().expect("gauge");
                    limit = gauge.data_points.last().map(|point| point.value);
                }
                "tartan.ci.slots.in_use" => panic!("replaced by at_grant"),
                _ => {}
            }
        }
        (grants, limit)
    };
    let admissions = async |enabled: bool, max: u32| {
        let reply = env
            .set_admissions(&env.owner_token, enabled, false, Some(max))
            .await;
        assert_eq!(reply.status(), 200);
    };
    let control = ci_control_handle(&env.client).expect("control");
    // One repository each, so that none waits for another's turn.
    let ask = async |attempt: &str| {
        control
            .send(AcquireCiSlot {
                repo_id: format!("measured-{attempt}"),
                run_id: format!("run_measured_{attempt}"),
                attempt_id: format!("att_measured_{attempt}"),
                lease_token: format!("lease_measured_{attempt}"),
                lease_ttl_ms: 300_000,
                pool: None,
            })
            .await
            .expect("ask for a slot")
    };
    let granted = |reply| matches!(reply, SlotAcquireResult::Acquired { .. });

    measured();
    admissions(true, 3).await;
    assert_eq!(measured(), ((0, None), Some(3)), "a changed limit");

    for attempt in ["a", "b", "c"] {
        assert!(granted(ask(attempt).await));
    }
    assert!(granted(ask("a").await), "a renewal");
    assert!(!granted(ask("d").await), "no slot is free");
    for attempt in ["a", "b", "c"] {
        control
            .send(ReleaseCiSlot {
                lease_token: format!("lease_measured_{attempt}"),
            })
            .await
            .expect("release");
    }
    assert_eq!(measured(), ((3, Some(3)), Some(3)), "the peak is kept");

    admissions(false, 3).await;
    assert!(!granted(ask("e").await), "admissions are off");
    assert_eq!(measured(), ((0, None), Some(3)));
    admissions(true, 2).await;
    // The one that was refused has stopped asking, and loses its place in the line.
    env.clock.advance(Duration::from_secs(301));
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
        .get_run(&env.writer_token, &inflight.run.run_id)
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
        .get_run(&env.writer_token, &queued.run.run_id)
        .await
        .json()
        .await
        .expect("still queued");
    assert_eq!(still_queued.run.state, "queued");

    // A push to the same ref starts its own run and leaves the one somebody asked for queued.
    let pushed = ci_ledger_handle(&env.client, &env.repo_id, None)
        .expect("ledger")
        .send(IngestRefUpdate {
            host_seq: 20,
            ref_name: "refs/heads/paused-branch".into(),
            old_sha: SHA_B.into(),
            new_sha: SHA_A.into(),
            project_name: "web".into(),
            project_root: ".".into(),
            pipeline_name: "ci".into(),
            inputs: Default::default(),
            environment: None,
        })
        .await
        .expect("ingests")
        .expect("a run");
    assert_ne!(pushed.run.run_id, queued.run.run_id);
    let asked_for: CiRunDetail = env
        .get_run(&env.writer_token, &queued.run.run_id)
        .await
        .json()
        .await
        .expect("asked for");
    assert_eq!(asked_for.run.state, "queued");

    // Re-enable admissions -> queued run dispatches and passes!
    let resume = env
        .set_admissions(&env.owner_token, true, false, Some(2))
        .await;
    assert_eq!(resume.status(), 200);
    env.reconcile(&env.repo_id, false).await;
    env.reconcile(&env.repo_id, false).await;
    let resumed: CiRunDetail = env
        .get_run(&env.writer_token, &queued.run.run_id)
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
            inputs: Default::default(),
            environment: None,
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
            inputs: Default::default(),
            environment: None,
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
        .get_run(&env.writer_token, &run_a.run.run_id)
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
            inputs: Default::default(),
            environment: None,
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
    // BuildKit signs in only once a push without a credential is challenged.
    let unsigned = env
        .http
        .post(format!("{}/v2/{quarantined}/blobs/uploads/", env.base))
        .send()
        .await
        .expect("unsigned push");
    assert_eq!(unsigned.status().as_u16(), 401);
    assert!(unsigned.headers().contains_key("www-authenticate"));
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

async fn ask_identity(
    env: &CiTestEnv,
    attempt: &str,
    secret: &str,
    audience: &str,
) -> (u16, serde_json::Value) {
    let reply = env
        .http
        .post(format!("{}/-/ci/attempts/{attempt}/identity", env.base))
        .bearer_auth(secret)
        .json(&json!({ "audience": audience }))
        .send()
        .await
        .expect("ask for an identity");
    let status = reply.status().as_u16();
    (status, reply.json().await.unwrap_or_default())
}

async fn test_jobs_get_a_signed_identity(env: &CiTestEnv) {
    let ledger = ci_ledger_handle(&env.client, &env.repo_id, None).expect("ledger");
    let audience = "https://secrets.example";
    let sha = "7777777777777777777777777777777777777777";
    let identity_secret = |attempt: &str| {
        let request = env
            .fake
            .create_calls()
            .into_iter()
            .find(|r| r.attempt_id == attempt)
            .expect("the attempt was dispatched");
        tartan_forge::ci::registry::identity_secret(attempt, &request.lease_token)
    };

    env.fake.script_for_head(sha, FakeScript::Hanging);
    let run = ledger
        .send(IngestRefUpdate {
            host_seq: 310,
            ref_name: "refs/heads/identity".into(),
            old_sha: ZERO_SHA.into(),
            new_sha: sha.into(),
            project_name: "web".into(),
            project_root: "projects/web".into(),
            pipeline_name: "ci".into(),
            inputs: Default::default(),
            environment: None,
        })
        .await
        .expect("run")
        .expect("detail");
    let attempt = run.attempts[0].attempt_id.clone();
    env.reconcile(&env.repo_id, false).await;
    let secret = identity_secret(&attempt);

    let (status, body) = ask_identity(env, &attempt, &secret, audience).await;
    assert_eq!(status, 200, "{body}");
    let token = body["token"].as_str().expect("token");
    let claims: serde_json::Value = serde_json::from_slice(
        &URL_SAFE_NO_PAD
            .decode(token.split('.').nth(1).expect("claims"))
            .expect("b64"),
    )
    .expect("json");
    assert_eq!(claims["iss"], env.base);
    assert_eq!(claims["aud"], audience);
    assert_eq!(
        claims["sub"],
        format!(
            "repo:{}:ref:refs/heads/identity:project:web:pipeline:ci",
            env.repo_path
        )
    );
    for (claim, value) in [
        ("repository", env.repo_path.as_str()),
        ("repository_id", env.repo_id.as_str()),
        ("ref", "refs/heads/identity"),
        ("sha", sha),
        ("event", "push"),
        ("project_root", "projects/web"),
        ("run_id", run.run.run_id.as_str()),
        ("attempt_id", attempt.as_str()),
    ] {
        assert_eq!(claims[claim], value, "{claim}");
    }

    // The runner's result secret is not good here, and the forge's own login is not for jobs.
    let request = env
        .fake
        .create_calls()
        .into_iter()
        .find(|r| r.attempt_id == attempt)
        .expect("dispatched");
    let result_secret = tartan_forge::ci::registry::result_secret(&attempt, &request.lease_token);
    let (status, _) = ask_identity(env, &attempt, &result_secret, audience).await;
    assert_eq!(status, 401);
    let (status, _) = ask_identity(env, &attempt, &secret, "federation.namespaceapis.com").await;
    assert_eq!(status, 403);

    // It ends with the attempt.
    assert!(
        env.fake
            .complete_attempt(&attempt, FakeScript::Pass { tasks: vec![] })
    );
    env.reconcile(&env.repo_id, false).await;
    let (status, _) = ask_identity(env, &attempt, &secret, audience).await;
    assert_eq!(status, 401);

    // Somebody who may start trusted runs can name main and any commit, so the run says nothing
    // about main.
    env.fake.push_script(FakeScript::Hanging);
    let DispatchCiReply::Created(manual) = ledger
        .send(ManualDispatchCi {
            project: "web".into(),
            project_root: None,
            pipeline: "ci".into(),
            ref_name: "refs/heads/main".into(),
            head_sha: "8888888888888888888888888888888888888888".into(),
            base_sha: None,
            no_base_reason: Some("manual".into()),
            idempotency_key: None,
            deadline_secs: None,
            policy_revision: None,
            trust_tier: Some("standard".into()),
            requested_by: "alice".into(),
            schedule_reconcile: false,
        })
        .await
        .expect("dispatch")
    else {
        panic!("expected Created");
    };
    env.reconcile(&env.repo_id, false).await;
    let attempt = manual.attempts[0].attempt_id.clone();
    let (status, body) = ask_identity(env, &attempt, &identity_secret(&attempt), audience).await;
    assert_eq!(status, 403, "{body}");
    assert!(
        body["error"]
            .as_str()
            .is_some_and(|e| e.contains("dispatched"))
    );
    assert!(
        env.fake
            .complete_attempt(&attempt, FakeScript::Pass { tasks: vec![] })
    );
    env.reconcile(&env.repo_id, false).await;
}

async fn test_security_and_failover_hardening(env: &CiTestEnv, actors: &mut common::Actors) {
    let ledger = ci_ledger_handle(&env.client, &env.repo_id, None).expect("ledger");
    // Use fresh SHAs not bound in `scripts_by_head_sha` by earlier tests.
    let sha_sec = "1111111111111111111111111111111111111111";
    let sha_dis = "2222222222222222222222222222222222222222";
    let sha_reap = "3333333333333333333333333333333333333333";
    let sha_lost = "4444444444444444444444444444444444444444";
    let sha_fence_new = "5555555555555555555555555555555555555555";
    let sha_fence_old = "6666666666666666666666666666666666666666";

    // 1. GetCiRun HTTP JSON must NEVER expose `lease_token`, and internal lease tokens must be
    //    256-bit CSPRNG hex (`lease_<64 hex>`), not ULIDs.
    env.fake.push_script(FakeScript::default());
    let resp = env
        .dispatch_manual(
            &env.writer_token,
            json!({
                "project": "web",
                "pipeline": "ci",
                "ref_name": "refs/heads/sec-lease-check",
                "head_sha": sha_sec,
                "no_base_reason": "manual",
            }),
        )
        .await;
    assert_eq!(resp.status(), 201);
    let raw_created: Value = resp.json().await.expect("raw created");
    assert!(
        raw_created["attempts"][0].get("lease_token").is_none(),
        "dispatch response must not leak lease_token"
    );
    let run_id = raw_created["run"]["run_id"]
        .as_str()
        .expect("run_id")
        .to_owned();
    let att_id = raw_created["attempts"][0]["attempt_id"]
        .as_str()
        .expect("att_id")
        .to_owned();
    let raw_get: Value = env
        .get_run(&env.writer_token, &run_id)
        .await
        .json()
        .await
        .expect("raw get");
    assert!(
        raw_get["attempts"][0].get("lease_token").is_none(),
        "GetCiRun must NEVER expose lease_token"
    );
    env.reconcile(&env.repo_id, false).await;
    let create_req = env
        .fake
        .create_calls()
        .into_iter()
        .find(|r| r.attempt_id == att_id)
        .expect("create call");
    let hex_part = create_req
        .lease_token
        .strip_prefix("lease_")
        .expect("lease_ prefix");
    assert_eq!(hex_part.len(), 64, "lease_token must be 256-bit hex");
    assert!(
        hex_part
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    );
    env.reconcile(&env.repo_id, false).await;

    // 2. BackendError::Disabled must fail attempt cleanly and release the slot (never wedge in dispatching).
    env.fake.push_script(FakeScript::Disabled);
    let resp = env
        .dispatch_manual(
            &env.writer_token,
            json!({
                "project": "web",
                "pipeline": "ci",
                "ref_name": "refs/heads/disabled-backend",
                "head_sha": sha_dis,
                "no_base_reason": "manual",
            }),
        )
        .await;
    assert_eq!(resp.status(), 201);
    let dis_detail: CiRunDetail = resp.json().await.expect("detail");
    env.reconcile(&env.repo_id, false).await;
    let dis_done: CiRunDetail = env
        .get_run(&env.writer_token, &dis_detail.run.run_id)
        .await
        .json()
        .await
        .expect("done");
    assert_eq!(dis_done.run.state, "infra_error");
    let ctrl_status = ci_control_handle(&env.client)
        .expect("ctrl")
        .send(tartan_forge::GetCiAdmissions {})
        .await
        .expect("status");
    assert_eq!(ctrl_status.active_slots, 0);

    // 3. Failed `backend.reap()` MUST NOT silently release the concurrency slot; it must queue a
    //    pending reap and release the slot only once reaping succeeds on a subsequent reconcile.
    //    Use `schedule_reconcile: false` so background scheduled ticks do not race our assertions.
    env.fake.push_script(FakeScript::default());
    let DispatchCiReply::Created(reap_detail) = ledger
        .send(ManualDispatchCi {
            project: "web".into(),
            project_root: None,
            pipeline: "ci".into(),
            ref_name: "refs/heads/reap-retry".into(),
            head_sha: sha_reap.into(),
            base_sha: None,
            no_base_reason: Some("manual".into()),
            idempotency_key: None,
            deadline_secs: None,
            policy_revision: None,
            trust_tier: None,
            requested_by: "alice".into(),
            schedule_reconcile: false,
        })
        .await
        .expect("dispatch reap-retry")
    else {
        panic!("expected Created for reap-retry");
    };
    env.reconcile(&env.repo_id, false).await; // queued -> running
    assert_eq!(
        env.set_admissions(&env.owner_token, true, false, Some(1))
            .await
            .status(),
        200
    );
    // Keep the backend unavailable across scheduled ticks and an actor restart.
    env.fake.fail_next_reaps(1000);
    tartan_forge::faults::arm(&env.repo_id, "ci_pending_reap_write");
    let failed = ledger
        .send(ReconcileCi {
            sync_repo_events: false,
        })
        .await;
    assert!(
        failed.is_err(),
        "failed cleanup insert must abort the transition"
    );
    assert!(!tartan_forge::faults::armed().contains(&env.repo_id));
    env.reconcile(&env.repo_id, false).await; // running -> passed, reap fails!

    let reap_done: CiRunDetail = env
        .get_run(&env.writer_token, &reap_detail.run.run_id)
        .await
        .json()
        .await
        .expect("done");
    assert_eq!(reap_done.run.state, "passed");
    assert_eq!(
        env.fake.active_instances().len(),
        1,
        "instance must still be active when reap fails"
    );
    let ctrl_held = ci_control_handle(&env.client)
        .expect("ctrl")
        .send(tartan_forge::GetCiAdmissions {})
        .await
        .expect("status");
    assert_eq!(
        ctrl_held.active_slots, 1,
        "slot must stay held while reap is pending"
    );

    let control = ci_control_handle(&env.client).expect("control");
    let slots = async || {
        control
            .send(GetCiAdmissions {})
            .await
            .expect("status")
            .active_slots
    };
    let id = env.fake.active_instances()[0].instance_id.clone();
    for step in 0..3 {
        env.clock.advance(Duration::from_secs(110));
        if step == 1 {
            let mut registry = Registry::new();
            register_actors(&mut registry);
            actors.restart(registry).await;
        }
        env.reconcile(&env.repo_id, false).await;
        assert_eq!(slots().await, 1);
    }
    assert_eq!(env.fake.active_instances().len(), 1);
    let other = control
        .send(AcquireCiSlot {
            repo_id: env.repo_id.clone(),
            run_id: "other_run".into(),
            attempt_id: "other_attempt".into(),
            lease_token: "other_lease".into(),
            lease_ttl_ms: 300_000,
            pool: None,
        })
        .await
        .expect("competing acquisition");
    assert!(matches!(other, SlotAcquireResult::CapacityFull { .. }));

    // A truly abandoned lease is still pruned. Resuming the ledger must
    // account for the outstanding machine even with admissions disabled.
    env.clock.advance(Duration::from_secs(310));
    assert_eq!(slots().await, 0);
    assert_eq!(
        env.set_admissions(&env.owner_token, false, false, None)
            .await
            .status(),
        200
    );
    env.reconcile(&env.repo_id, false).await;
    assert_eq!(slots().await, 1);

    // Simulate the orphan sweep winning the destruction race.
    env.fake.fail_next_reaps(0);
    tartan_forge::ci::RunnerBackend::reap(env.fake.as_ref(), &id)
        .await
        .expect("sweeper");
    env.reconcile(&env.repo_id, false).await;
    env.reconcile(&env.repo_id, false).await;
    assert!(env.fake.active_instances().is_empty());
    assert_eq!(slots().await, 0);
    assert_eq!(
        env.fake
            .reaped_instances()
            .iter()
            .filter(|i| **i == id)
            .count(),
        1
    );
    let events = ledger
        .send(tartan_forge::ReadRecentEvents {
            before: None,
            limit: 100,
        })
        .await
        .expect("events");
    assert_eq!(
        events
            .iter()
            .filter(
                |e| e.kind == "ci.attempt.completed" && e.data["run_id"] == reap_detail.run.run_id
            )
            .count(),
        1,
        "one committed outcome"
    );
    assert_eq!(
        env.set_admissions(&env.owner_token, true, false, Some(2))
            .await
            .status(),
        200
    );

    // 4. A ledger that stalls past its lease keeps the slot while no other attempt has taken
    //    it; a lease another attempt displaced (`RenewCiSlot -> false`) must cancel/abort the
    //    running attempt and reap its instance rather than violating `max_concurrent`.
    env.fake.push_script(FakeScript::Hanging);
    let DispatchCiReply::Created(lost_detail) = ledger
        .send(ManualDispatchCi {
            project: "web".into(),
            project_root: None,
            pipeline: "ci".into(),
            ref_name: "refs/heads/lease-lost".into(),
            head_sha: sha_lost.into(),
            base_sha: None,
            no_base_reason: Some("manual".into()),
            idempotency_key: None,
            deadline_secs: Some(1_800),
            policy_revision: None,
            trust_tier: None,
            requested_by: "alice".into(),
            schedule_reconcile: false,
        })
        .await
        .expect("dispatch lease-lost")
    else {
        panic!("expected Created for lease-lost");
    };
    env.reconcile(&env.repo_id, false).await; // queued -> running
    // The ledger misses its whole renewal window (LEASE_TTL_MS is 300s). Nothing else wanted
    // the slot, so the next reconcile renews it and the build carries on.
    env.clock.advance(Duration::from_secs(310));
    env.reconcile(&env.repo_id, false).await;
    let stalled: CiRunDetail = env
        .get_run(&env.writer_token, &lost_detail.run.run_id)
        .await
        .json()
        .await
        .expect("stalled");
    assert_eq!(stalled.attempts[0].state, "running");

    // Stalled again, and this time another attempt acquires a slot first: acquiring prunes the
    // expired lease, so RenewCiSlot returns `Ok(false)` and the attempt is cancelled.
    env.clock.advance(Duration::from_secs(310));
    let control = ci_control_handle(&env.client).expect("ctrl");
    let competitor = control
        .send(AcquireCiSlot {
            repo_id: env.repo_id.clone(),
            run_id: "run_competitor".into(),
            attempt_id: "att_competitor".into(),
            lease_token: "lease_competitor".into(),
            lease_ttl_ms: 300_000,
            pool: None,
        })
        .await
        .expect("acquire competitor");
    assert!(matches!(competitor, SlotAcquireResult::Acquired { .. }));
    env.reconcile(&env.repo_id, false).await;
    control
        .send(ReleaseCiSlot {
            lease_token: "lease_competitor".into(),
        })
        .await
        .expect("release competitor");

    let lost_done: CiRunDetail = env
        .get_run(&env.writer_token, &lost_detail.run.run_id)
        .await
        .json()
        .await
        .expect("done");
    assert_eq!(lost_done.run.state, "infra_error");
    assert!(
        lost_done.attempts[0]
            .failure_reason
            .as_deref()
            .is_some_and(|r| r.contains("lease lost")),
        "expected lease loss failure_reason, got {:?}",
        lost_done.attempts[0].failure_reason
    );
    assert!(env.fake.active_instances().is_empty());

    // 5. ManualDispatchCi monotonic `ci_checks` fencing: a push establishes head_seq=500 on
    //    sha_fence_new; a subsequent manual dispatch for older sha_fence_old must NOT overwrite or
    //    regress ci_checks!
    env.fake
        .script_for_head(sha_fence_new, FakeScript::default());
    env.fake
        .script_for_head(sha_fence_old, FakeScript::default());
    let push_run = ledger
        .send(IngestRefUpdate {
            host_seq: 500,
            ref_name: "refs/heads/manual-fence".into(),
            old_sha: ZERO_SHA.into(),
            new_sha: sha_fence_new.into(),
            project_name: "web".into(),
            project_root: ".".into(),
            pipeline_name: "ci".into(),
            inputs: Default::default(),
            environment: None,
        })
        .await
        .expect("push")
        .expect("detail");
    env.reconcile(&env.repo_id, false).await;
    env.reconcile(&env.repo_id, false).await;

    let stale_manual_resp = env
        .dispatch_manual(
            &env.writer_token,
            json!({
                "project": "web",
                "pipeline": "ci",
                "ref_name": "refs/heads/manual-fence",
                "head_sha": sha_fence_old,
                "no_base_reason": "manual old sha",
            }),
        )
        .await;
    assert_eq!(stale_manual_resp.status(), 201);
    let stale_manual: CiRunDetail = stale_manual_resp.json().await.expect("stale manual");
    env.reconcile(&env.repo_id, false).await;
    env.reconcile(&env.repo_id, false).await;

    let stale_done: CiRunDetail = env
        .get_run(&env.writer_token, &stale_manual.run.run_id)
        .await
        .json()
        .await
        .expect("stale done");
    assert_eq!(stale_done.run.state, "passed");

    let checks = env.list_checks(&env.reader_token).await;
    let fenced = checks
        .iter()
        .find(|c| c.ref_name == "refs/heads/manual-fence")
        .expect("manual-fence check");
    assert_eq!(
        fenced.head_sha, sha_fence_new,
        "manual dispatch for older SHA must never regress ci_checks"
    );
    assert_eq!(fenced.head_seq, 500);
    assert_eq!(fenced.active_run_id, push_run.run.run_id);

    // 6. HTTP `limit` query param is clamped cleanly (limit=0 -> 1, limit=99999 -> <= 200).
    let zero_limit_resp = env
        .http
        .get(format!(
            "{}/-/api/tree/{}/-/ci/runs?limit=0",
            env.base, env.repo_path
        ))
        .bearer_auth(&env.writer_token)
        .send()
        .await
        .expect("limit 0");
    assert_eq!(zero_limit_resp.status(), 200);
    let zero_runs: Vec<CiRunSummary> = zero_limit_resp.json().await.expect("runs");
    assert_eq!(zero_runs.len(), 1);

    let huge_limit_resp = env
        .http
        .get(format!(
            "{}/-/api/tree/{}/-/ci/runs?limit=99999",
            env.base, env.repo_path
        ))
        .bearer_auth(&env.writer_token)
        .send()
        .await
        .expect("limit huge");
    assert_eq!(huge_limit_resp.status(), 200);
    let huge_runs: Vec<CiRunSummary> = huge_limit_resp.json().await.expect("runs");
    assert!(huge_runs.len() <= 200);

    // 7. Promotion outbox retry: if reading a pushed manifest fails transiently when the attempt
    //    passes, the attempt's promotion is queued in `ci_pending_promotions` and retried on the
    //    next reconcile rather than stranding the passed build's image.
    let sha_promo = "ffffffffffffffffffffffffffffffffffffffff";
    env.fake.script_for_head(sha_promo, FakeScript::Hanging);
    let promo_run = ledger
        .send(IngestRefUpdate {
            host_seq: 600,
            ref_name: "refs/heads/promo-retry".into(),
            old_sha: ZERO_SHA.into(),
            new_sha: sha_promo.into(),
            project_name: "web".into(),
            project_root: ".".into(),
            pipeline_name: "ci".into(),
            inputs: Default::default(),
            environment: None,
        })
        .await
        .expect("promo run")
        .expect("detail");
    let promo_att = promo_run.attempts[0].attempt_id.clone();
    env.reconcile(&env.repo_id, false).await;
    let promo_req = env
        .fake
        .create_calls()
        .into_iter()
        .find(|r| r.attempt_id == promo_att)
        .expect("dispatched promo attempt");
    let promo_grant = basic(&tartan_forge::ci::registry::registry_grant(
        &promo_att,
        &promo_req.lease_token,
    ));
    let quarantined = format!("{}/ci/{promo_att}/api", env.repo_path);
    let (status, digest) = push_image(env, &promo_grant, &quarantined, sha_promo, sha_promo).await;
    assert_eq!(status, 201);

    // Simulate transient object store failure during initial promotion by removing the manifest
    // blob before the attempt passes.
    let hex_digest = digest.strip_prefix("sha256:").expect("sha256 digest");
    let blob_path = object_store::path::Path::from(format!("registry/blobs/sha256/{hex_digest}"));
    let saved_manifest = env
        .objects
        .get(&blob_path)
        .await
        .expect("get manifest blob")
        .bytes()
        .await
        .expect("manifest bytes");
    env.objects
        .delete(&blob_path)
        .await
        .expect("temporarily remove manifest blob");

    assert!(env.fake.complete_attempt(
        &promo_att,
        FakeScript::Pass {
            tasks: vec![FakeTaskResult::passed("image")],
        },
    ));
    env.reconcile(&env.repo_id, false).await;

    // Initial promotion failed transiently -> target tag is not yet present.
    let not_yet = env
        .http
        .head(format!(
            "{}/v2/{}/api/manifests/{sha_promo}",
            env.base, env.repo_path
        ))
        .bearer_auth(&env.reader_token)
        .send()
        .await
        .expect("head before retry");
    assert_eq!(not_yet.status().as_u16(), 404);

    // Restore object store blob and reconcile -> outbox retries promotion and succeeds!
    env.objects
        .put(&blob_path, saved_manifest.into())
        .await
        .expect("restore manifest blob");
    env.reconcile(&env.repo_id, false).await;

    let promoted = env
        .http
        .head(format!(
            "{}/v2/{}/api/manifests/{sha_promo}",
            env.base, env.repo_path
        ))
        .bearer_auth(&env.reader_token)
        .send()
        .await
        .expect("head after retry");
    assert_eq!(
        promoted.status().as_u16(),
        200,
        "pending promotion outbox must retry and promote the image once transient error clears"
    );
}

const BATCH_BYTES: usize = 30_000;

#[derive(Debug, PartialEq, Eq)]
enum Refusal {
    Full,
    // Rivet 3.0.6 can redact SQLite's cause. A repeatable refusal near
    // capacity is useful evidence for recovery, but is not a SQLITE_FULL code.
    OpaqueSqlite,
}

fn classify_refusal(seq: i64, errors: &[String]) -> Result<Refusal> {
    anyhow::ensure!(
        errors.len() >= 3,
        "incomplete write retries at {seq}: {errors:?}"
    );
    if errors
        .iter()
        .all(|e| e.contains("SQLITE_FULL") || e.contains("database or disk is full"))
    {
        return Ok(Refusal::Full);
    }
    let bytes = seq.saturating_sub(1).saturating_mul(BATCH_BYTES as i64);
    if bytes >= 240 * 1024 * 1024
        && errors
            .iter()
            .all(|e| e.contains("sqlite/remote_execution_failed"))
    {
        return Ok(Refusal::OpaqueSqlite);
    }
    anyhow::bail!("ambiguous write failure at batch {seq} after {bytes} payload bytes: {errors:?}")
}

/// Keep the sequence fixed across retries. An accepted retry advances to the
/// next batch. Only repeated storage failures can end the fill phase.
async fn print_output(
    env: &CiTestEnv,
    run: &str,
    attempt: &str,
    secret: &str,
    most: i64,
) -> Result<Option<(i64, Refusal)>> {
    let ledger = ci_ledger_handle(&env.client, &env.repo_id, None)?;
    let event = json!({ "category": { "type": "Ci" }, "pad": "x".repeat(BATCH_BYTES) });
    for seq in 1..=most {
        let mut errors = Vec::new();
        loop {
            let recorded = ledger
                .send(tartan_forge::RecordRunnerEvents {
                    attempt_id: attempt.to_owned(),
                    secret: secret.to_owned(),
                    seq,
                    events: vec![event.clone()],
                })
                .await;
            match recorded {
                Ok(true) => break,
                Ok(false) => {
                    let detail = ledger
                        .send(tartan_forge::GetCiRun {
                            run_id: run.to_owned(),
                        })
                        .await?;
                    let state = detail.map(|d| d.run.state);
                    anyhow::bail!(
                        "attempt {attempt} rejected batch {seq}, run state {state:?}, previous errors {errors:?}"
                    );
                }
                Err(error) => {
                    errors.push(format!("{error:#}"));
                    if errors.len() == 3 {
                        let refusal = classify_refusal(seq, &errors)?;
                        eprintln!("write refused at batch {seq} ({refusal:?}), causes {errors:?}");
                        return Ok(Some((seq, refusal)));
                    }
                    tokio::time::sleep(Duration::from_millis(150)).await;
                }
            }
        }
    }
    Ok(None)
}

/// Archive objects are immutable and named by zero-padded sequence ranges.
/// Keep that ordering even when the store returns an earlier object later.
async fn archived_prefix(
    store: &dyn object_store::ObjectStore,
    repo: &str,
    attempt: &str,
    minimum: usize,
    budget: Duration,
) -> Result<usize> {
    let archive = object_store::path::Path::from(format!("ci-ledger-archive/{repo}/events"));
    let mut parts = std::collections::BTreeMap::new();
    let mut count = 0;
    let mut prefix = 0;
    let wait = async {
        loop {
            let listed =
                futures_util::TryStreamExt::try_collect::<Vec<_>>(store.list(Some(&archive)))
                    .await?;
            for object in listed {
                let path = object.location;
                if parts.contains_key(&path) {
                    continue;
                }
                let body = store.get(&path).await?.bytes().await?;
                let mut sequences = Vec::new();
                for line in std::str::from_utf8(&body)?.lines() {
                    let row: Value = serde_json::from_str(line)?;
                    let data: Value = serde_json::from_str(
                        row["data"]
                            .as_str()
                            .ok_or_else(|| anyhow::anyhow!("invalid archive row in {path}"))?,
                    )?;
                    if data["attempt_id"] == attempt {
                        sequences.push(
                            data["seq"]
                                .as_i64()
                                .ok_or_else(|| anyhow::anyhow!("invalid sequence in {path}"))?,
                        );
                    }
                }
                count += sequences.len();
                parts.insert(path, sequences);
            }
            prefix = parts
                .values()
                .flatten()
                .zip(1_i64..)
                .take_while(|(actual, expected)| **actual == *expected)
                .count();
            if prefix >= minimum && prefix == count {
                return Ok::<_, anyhow::Error>(prefix);
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    };
    tokio::time::timeout(budget, wait).await.map_err(|_| anyhow::anyhow!(
        "archive for {attempt} did not reach {minimum} contiguous batches in {budget:?}, saw {count} in {} objects, contiguous prefix {prefix}", parts.len()
    ))?
}

#[test]
fn transport_errors_and_early_sql_errors_do_not_prove_capacity() {
    let errors = |message: &str| vec![message.to_owned(); 3];
    assert!(classify_refusal(8600, &errors("transport closed")).is_err());
    let opaque = errors("sqlite/remote_execution_failed");
    assert!(classify_refusal(2, &opaque).is_err());
    assert!(classify_refusal(8600, &opaque[..1]).is_err());
    assert_eq!(
        classify_refusal(8600, &opaque).expect("repeatable"),
        Refusal::OpaqueSqlite
    );
    assert_eq!(
        classify_refusal(8600, &errors("SQLITE_FULL")).expect("full"),
        Refusal::Full
    );
}

#[tokio::test]
async fn archive_progress_waits_for_missing_ranges_and_times_out_on_a_gap() -> Result<()> {
    let store = object_store::memory::InMemory::new();
    let put = async |seq: i64| -> Result<()> {
        let path =
            object_store::path::Path::from(format!("ci-ledger-archive/repo/events/{seq:012}"));
        let row = json!({"data":json!({"attempt_id":"a","seq":seq}).to_string()});
        store.put(&path, row.to_string().into()).await?;
        Ok(())
    };
    put(2).await?;
    let incomplete = archived_prefix(&store, "repo", "a", 1, Duration::from_millis(50)).await;
    assert!(
        incomplete
            .expect_err("gap")
            .to_string()
            .contains("contiguous prefix 0")
    );
    let delayed = async {
        tokio::time::sleep(Duration::from_millis(25)).await;
        put(1).await
    };
    let (seen, ()) = tokio::try_join!(
        archived_prefix(&store, "repo", "a", 2, Duration::from_secs(5)),
        delayed
    )?;
    assert_eq!(seen, 2);
    Ok(())
}

/// The engine refuses writes that would make a database larger than 256 MiB. A ledger that got
/// there can record nothing and end no attempt, until it deletes the output of old builds.
async fn test_a_full_ledger_makes_room_for_itself(env: &CiTestEnv, actors: &mut common::Actors) {
    let start = async |branch: &str, deadline_secs: u64| {
        env.fake.push_script(FakeScript::Hanging);
        let created: CiRunDetail = env
            .dispatch_manual(
                &env.writer_token,
                json!({
                    "project": "web",
                    "deadline_secs": deadline_secs,
                    "pipeline": "ci",
                    "ref_name": format!("refs/heads/{branch}"),
                    "head_sha": SHA_A,
                    "no_base_reason": "manual",
                }),
            )
            .await
            .json()
            .await
            .expect("created");
        env.reconcile(&env.repo_id, false).await;
        let attempt = created.attempts[0].attempt_id.clone();
        let request = env
            .fake
            .create_calls()
            .into_iter()
            .find(|r| r.attempt_id == attempt)
            .expect("dispatched");
        let secret = tartan_forge::ci::registry::result_secret(&attempt, &request.lease_token);
        (created.run.run_id, attempt, secret)
    };

    let (run, attempt, secret) = start("full", 3_600).await;
    let (seq, refusal) = print_output(env, &run, &attempt, &secret, 12_000)
        .await
        .expect("fill the ledger")
        .expect("expected a persistent storage refusal");
    if refusal == Refusal::OpaqueSqlite {
        eprintln!(
            "Rivet redacted the SQLite cause at batch {seq}. Checking recovery from sustained storage pressure."
        );
    }

    env.clock.advance(Duration::from_secs(2 * 60 * 60));
    // Nobody asks for anything but the run: a release restarts the ledger, and the rest it does
    // by itself.
    let mut registry = Registry::new();
    register_actors(&mut registry);
    actors.restart(registry).await;
    let mut state = String::new();
    for _ in 0..180 {
        let detail: CiRunDetail = env
            .get_run(&env.writer_token, &run)
            .await
            .json()
            .await
            .expect("the run");
        state = detail.run.state;
        if state == "timed_out" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    assert_eq!(state, "timed_out", "the attempt it could not end has ended");

    // A terminal state can become visible long before archiving is done.
    let archived = archived_prefix(
        env.objects.as_ref(),
        &env.repo_id,
        &attempt,
        4001,
        Duration::from_secs(180),
    )
    .await
    .expect("archive progress");
    assert!(
        archived < seq as usize,
        "archive includes an unaccepted batch"
    );
    eprintln!("archived {archived} contiguous batches before admitting the next run");

    let (run, attempt, secret) = start("room", 300).await;
    assert_eq!(
        print_output(env, &run, &attempt, &secret, 500)
            .await
            .expect("verify free space"),
        None
    );
    env.clock.advance(Duration::from_secs(10 * 60));
    env.reconcile(&env.repo_id, false).await;
    let detail: CiRunDetail = env
        .get_run(&env.writer_token, &run)
        .await
        .json()
        .await
        .expect("the run");
    assert_eq!(detail.run.state, "timed_out");
}
