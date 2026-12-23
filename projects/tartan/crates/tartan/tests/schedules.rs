//! Cuenv Build starts a pipeline on the default branch when its schedule comes round, once even
//! though it is installed on the project and on the repository, and when a person asks for one
//! that they may start. A push starts neither.
//!
//! Needs `RIVET_ENGINE_BINARY_PATH`, `TARTAN_CUENV_BUILD_PACKAGE`, `TARTAN_MODULE_SOURCE` and
//! `CUE_BIN` (see `scripts/e2e.sh`).

mod common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use common::{Forge, package};
use serde_json::{Value, json};
use tartan_config::deployment::Readers;
use tartan_forge::ci::registry::{identity_secret, result_secret};
use tartan_forge::ci::{FakeRunnerBackend, FakeScript};
use tartan_forge::{
    CiRunSummary, IdentifyAttempt, IdentifyAttemptReply, ListCiRuns, ReconcileCi,
    RecordRunnerEvents, RunOrigin, ci_ledger_handle,
};

const EXTENSION: &str = "cuenv-build.tartan.rawkode.academy";
const REPO: &str = "acme/mono";
const MODULE: &str = "module: \"example.com/mono\"\nlanguage: version: \"v0.14.1\"\n";

const PIPELINES: &str = r#"package cuenv

name: "web"
ci: {
	providers: ["tartan"]
	pipelines: {
		test: when: branch: "main"
		nightly: when: scheduled: "* * * * *"
		release: when: manual: true
	}
}
"#;

struct World {
    forge: Forge,
    runner: Arc<FakeRunnerBackend>,
    repo_id: String,
}

impl World {
    async fn runs(&self) -> Vec<CiRunSummary> {
        let ledger = ci_ledger_handle(&self.forge.client, &self.repo_id, None).expect("ledger");
        ledger
            .send(ReconcileCi {
                sync_repo_events: true,
            })
            .await
            .expect("reconciles");
        ledger
            .send(ListCiRuns::default())
            .await
            .expect("lists runs")
    }

    /// The runs of `pipeline` for `sha`, once there is one that has started.
    async fn started(&self, pipeline: &str, sha: &str) -> Vec<CiRunSummary> {
        let start = Instant::now();
        loop {
            let all = self.runs().await;
            let mut runs = all.clone();
            runs.retain(|run| run.pipeline_name == pipeline && run.head_sha == sha);
            if runs.iter().any(|run| run.state == "running") {
                return runs;
            }
            // A schedule comes round every minute.
            if start.elapsed() > Duration::from_secs(100) {
                let listed = self.tool("pipelines", json!({})).await;
                panic!("{pipeline} did not start: {listed:#?} {all:#?}");
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }

    /// The event in the identity that the first attempt of `run` gets.
    async fn identified_by(&self, run: &CiRunSummary) -> String {
        let request = self
            .runner
            .create_calls()
            .into_iter()
            .find(|request| request.run_id == run.run_id)
            .expect("the run started");
        let reply = ci_ledger_handle(&self.forge.client, &self.repo_id, None)
            .expect("ledger")
            .send(IdentifyAttempt {
                secret: identity_secret(&request.attempt_id, &request.lease_token),
                attempt_id: request.attempt_id,
            })
            .await
            .expect("answers");
        match reply {
            IdentifyAttemptReply::Job(job) => {
                assert_eq!(job.ref_name, "refs/heads/main");
                assert_eq!(job.event, request.event);
                job.event
            }
            other => panic!("no identity: {other:?}"),
        }
    }

    /// Has the first attempt of `run` print `lines` as the output of `task`, in batch `seq`.
    async fn print(&self, run: &CiRunSummary, seq: i64, task: &str, lines: &[String]) {
        let request = self
            .runner
            .create_calls()
            .into_iter()
            .find(|request| request.run_id == run.run_id)
            .expect("the run started");
        let events = lines
            .iter()
            .map(|line| {
                json!({ "category": { "type": "Task", "data": { "event": "Output", "data": {
                    "name": task, "stream": "stdout", "content": line } } } })
            })
            .collect();
        let recorded = ci_ledger_handle(&self.forge.client, &self.repo_id, None)
            .expect("ledger")
            .send(RecordRunnerEvents {
                secret: result_secret(&request.attempt_id, &request.lease_token),
                attempt_id: request.attempt_id,
                seq,
                events,
            })
            .await
            .expect("records");
        assert!(recorded, "the attempt runs");
    }

    /// The output of `task` in `run`, once Cuenv Build has all `lines` of it.
    async fn printed(&self, run: &CiRunSummary, task: &str, lines: i64) -> Vec<Value> {
        let start = Instant::now();
        loop {
            let (status, found) = self
                .tool("tasks", json!({"run_id": run.run_id, "task": task}))
                .await;
            let read = found["attempt"]["tasks"]
                .as_array()
                .and_then(|tasks| tasks.iter().find(|item| item["name"] == task))
                .is_some_and(|item| item["lines"] == lines);
            if status == 200 && read {
                return found["output"][0]["lines"]
                    .as_array()
                    .expect("lines")
                    .clone();
            }
            assert!(start.elapsed() < Duration::from_secs(45), "{found:#}");
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }

    async fn tool(&self, tool: &str, args: Value) -> (u16, Value) {
        self.forge
            .post(
                &format!("/-/api/tree/{REPO}/-/extensions/{EXTENSION}/tools/{tool}"),
                args,
            )
            .await
    }

    /// The forge accepts every page of the extension, on the repository and on the project, for
    /// whoever may see builds and for no other reader, and the tool the list of builds names answers.
    async fn pages_render(&self, run: &CiRunSummary) {
        // Bob reads the repository, and holds no permission in it.
        let open = self.forge.gateway(Readers::SignedIn, Vec::new()).await;
        let bob = common::sign_in(&open, "bob.test", "/", None)
            .await
            .session();
        let as_bob = async |path: &str, body: &Value| {
            common::browser()
                .post(format!("{open}{path}"))
                .header("cookie", format!("tartan_session={bob}"))
                .header("origin", &open)
                .json(body)
                .send()
                .await
                .expect("answers")
                .status()
                .as_u16()
        };
        for node in [format!("{REPO}/-"), format!("{REPO}/-/projects/web")] {
            let base = format!("/-/api/tree/{node}/extensions/{EXTENSION}");
            let pages = [
                ("builds", json!({})),
                ("pipelines", json!({"route": "pipelines"})),
                ("build", json!({"route": run.run_id})),
            ];
            for (page, body) in pages {
                let path = format!("{base}/render/{page}");
                let (status, body_seen) = self.forge.post(&path, body.clone()).await;
                assert_eq!(status, 200, "{path}: {body_seen}");
                assert_eq!(as_bob(&path, &body).await, 403, "{path}");
            }
            let (_, page) = self
                .forge
                .post(&format!("{base}/render/builds"), json!({}))
                .await;
            let query = page["root"]["children"]
                .as_array()
                .and_then(|nodes| nodes.iter().find(|node| node["t"] == "query"))
                .unwrap_or_else(|| panic!("no list of builds: {page:#}"));
            let tool = query["tool"].as_str().expect("a tool");
            let path = format!("{base}/tools/{tool}");
            let (status, listed) = self.forge.post(&path, query["args"].clone()).await;
            assert_eq!(status, 200, "{listed}");
            let rows = listed[query["items"].as_str().expect("items")]
                .as_array()
                .expect("rows");
            assert!(rows.iter().any(|row| row["run_id"] == run.run_id.as_str()));
            assert_eq!(as_bob(&path, &query["args"]).await, 403, "{path}");
        }
    }

    async fn pipeline(&self, name: &str, done: impl Fn(&Value) -> bool) -> Value {
        let start = Instant::now();
        loop {
            let (status, listed) = self.tool("pipelines", json!({})).await;
            assert_eq!(status, 200, "{listed}");
            let found = listed["pipelines"]
                .as_array()
                .and_then(|all| all.iter().find(|item| item["pipeline"] == name));
            if let Some(found) = found.filter(|found| done(found)) {
                return found.clone();
            }
            assert!(start.elapsed() < Duration::from_secs(45), "{listed:#}");
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs TARTAN_CUENV_BUILD_PACKAGE, the module source and a Rivet engine; run scripts/e2e.sh"]
async fn a_pipeline_starts_on_its_schedule_or_when_asked() {
    let runner = Arc::new(FakeRunnerBackend::new());
    runner.set_default_script(FakeScript::Hanging);
    let forge = Forge::start_with_runner("schedules", runner.clone()).await;
    let build = package("TARTAN_CUENV_BUILD_PACKAGE");
    let version = build.manifest.version.clone();
    forge.publish(&build, &build.manifest.raw).await;
    forge
        .ok("/-/api/tree", json!({"kind": "group", "slug": "acme"}))
        .await;
    let repo = forge
        .ok("/-/api/tree/acme", json!({"kind": "repo", "slug": "mono"}))
        .await;
    let world = World {
        repo_id: repo["id"].as_str().expect("id").to_owned(),
        runner,
        forge,
    };
    let installed = format!(
        "package tartan\n\nlet build = extensions.\"{EXTENSION}\"\n\nextensions: \"{EXTENSION}\": {{\n\tversion: \"{version}\"\n\tsettings: {{}}\n}}\n\nprojects: extensions: \"{EXTENSION}\": build\n"
    );
    let sha = world
        .forge
        .push_files(
            REPO,
            &[
                ("cue.mod/module.cue", MODULE),
                ("web/env.cue", PIPELINES),
                ("tartan.cue", &installed),
            ],
        )
        .await;

    world
        .forge
        .git
        .mains
        .lock()
        .expect("never poisoned")
        .insert(REPO.into(), sha.clone());

    // The schedule comes round for the repository's installation and the project's: one run.
    let scheduled = world.started("nightly", &sha).await;
    let first = scheduled.last().expect("a run");
    assert_eq!(first.origin, Some(RunOrigin::Schedule));
    assert_eq!(first.no_base_reason.as_deref(), Some("schedule"));
    assert_eq!(first.requested_by, None);
    assert_eq!(first.trust_tier, "standard");
    assert_eq!(world.identified_by(first).await, "schedule");
    let nightly = world
        .pipeline("nightly", |found| found["last_start"]["run_id"].is_string())
        .await;
    assert_eq!(nightly["schedules"], json!(["* * * * *"]));
    assert_eq!(nightly["manual"], false);
    assert!(nightly["next_ms"].is_i64(), "{nightly:#}");
    let minutes = {
        let mut keys: Vec<String> = world
            .runs()
            .await
            .into_iter()
            .filter(|run| run.pipeline_name == "nightly")
            .map(|run| run.dedupe_key)
            .collect();
        let all = keys.len();
        keys.sort();
        keys.dedup_by_key(|key| key.rsplit('@').next().map(str::to_owned));
        (all, keys.len())
    };
    assert_eq!(minutes.0, minutes.1, "one run each time");

    // Nobody starts what has no `manual`, and there is nothing else to start.
    let (status, body) = world
        .tool("start", json!({"project": "web", "pipeline": "nightly"}))
        .await;
    assert!((400..500).contains(&status), "{status} {body}");
    let (status, body) = world
        .tool("start", json!({"project": "web", "pipeline": "gone"}))
        .await;
    assert_eq!(status, 404, "{body}");
    assert!(
        !world
            .runs()
            .await
            .iter()
            .any(|run| run.pipeline_name == "release"),
        "a push doesn't start it"
    );

    // Somebody who may run builds starts the other one, and sees its run.
    let (status, body) = world
        .tool("start", json!({"project": "web", "pipeline": "release"}))
        .await;
    assert_eq!(status, 200, "{body}");
    let released = world.started("release", &sha).await;
    assert_eq!(released.len(), 1);
    assert_eq!(released[0].origin, Some(RunOrigin::Person));
    assert!(released[0].requested_by.is_some());
    assert_eq!(world.identified_by(&released[0]).await, "manual");
    let release = world
        .pipeline("release", |found| found["last_start"]["run_id"].is_string())
        .await;
    assert_eq!(release["last_start"]["run_id"], released[0].run_id.as_str());
    assert_eq!(
        release["last_start"]["by"].as_str(),
        released[0].requested_by.as_deref()
    );

    world.pages_render(&released[0]).await;

    // What a task prints is kept and shown.
    let lines = ["one".to_owned(), "two".to_owned()];
    world.print(&released[0], 1, "build", &lines).await;
    let shown = world.printed(&released[0], "build", 2).await;
    assert_eq!(
        shown,
        [
            json!({"stream": "stdout", "line": "one"}),
            json!({"stream": "stdout", "line": "two"})
        ]
    );

    // A later commit without the schedule takes it away.
    let without = PIPELINES.replace("scheduled: \"* * * * *\"", "manual: true");
    world
        .forge
        .push_files(
            REPO,
            &[
                ("cue.mod/module.cue", MODULE),
                ("web/env.cue", &without),
                ("tartan.cue", &installed),
            ],
        )
        .await;
    world
        .pipeline("nightly", |found| {
            found["manual"] == true && found["next_ms"].is_null()
        })
        .await;
    world.forge.stop().await;
}
