//! Cuenv Build starts a pipeline on the default branch when its schedule comes round, once even
//! though it is installed on the project and on the repository, and when a person asks for one
//! that they may start. A push starts neither. A person sets the inputs that a pipeline declares, and
//! a schedule that fails gets an issue.
//!
//! Needs `RIVET_ENGINE_BINARY_PATH`, `TARTAN_CUENV_BUILD_PACKAGE`, `TARTAN_ISSUES_PACKAGE`,
//! `TARTAN_MODULE_SOURCE` and
//! `CUE_BIN` (see `scripts/e2e.sh`).

mod common;

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::{Forge, package};
use serde_json::{Value, json};
use tartan_config::deployment::Readers;
use tartan_forge::ci::registry::{identity_secret, result_secret};
use tartan_forge::ci::{CreateInstanceRequest, FakeRunnerBackend, FakeScript};
use tartan_forge::{
    CiRunSummary, IdentifyAttempt, IdentifyAttemptReply, ListCiRuns, ReconcileCi,
    RecordRunnerEvents, RerunCiRun, RunOrigin, ci_ledger_handle,
};

const EXTENSION: &str = "cuenv-build.tartan.rawkode.academy";
const ISSUES: &str = "issues.tartan.rawkode.academy";
const REPO: &str = "acme/mono";
const ALERTS: &str = "acme/alerts";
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

const WITH_INPUTS: &str = r#"package cuenv

name: "web"
ci: {
	providers: ["tartan"]
	pipelines: {
		nightly: when: scheduled: "* * * * *"
		release: when: {
			branch: "main"
			manual: {
				track: {
					description: "Google Play track"
					type:        "choice"
					options: ["internal", "beta"]
					default: "internal"
				}
				"dry-run": type: "boolean"
			}
		}
		announce: when: manual: to: required: true
		deploy: when: manual: target: type: "environment"
	}
}
"#;

struct World {
    forge: Forge,
    runner: Arc<FakeRunnerBackend>,
    repo_id: String,
    repo: &'static str,
}

impl World {
    /// A forge with Cuenv Build published and an empty repository, and Cuenv Build's version.
    async fn start() -> (World, String) {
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
            repo: REPO,
        };
        (world, version)
    }

    /// The same forge, now with the new empty repository `repo` of the group.
    async fn in_new_repo(self, repo: &'static str) -> World {
        let slug = repo.rsplit('/').next().expect("a slug");
        let made = self
            .forge
            .ok("/-/api/tree/acme", json!({"kind": "repo", "slug": slug}))
            .await;
        World {
            repo_id: made["id"].as_str().expect("id").to_owned(),
            repo,
            ..self
        }
    }

    /// The first attempt of `run`, as the runner was asked for it.
    fn request(&self, run: &CiRunSummary) -> CreateInstanceRequest {
        self.runner
            .create_calls()
            .into_iter()
            .find(|request| request.run_id == run.run_id)
            .expect("the run started")
    }

    /// Ends the attempt of `run` that is under way.
    fn end(&self, run: &str, script: FakeScript) {
        let request = self
            .runner
            .create_calls()
            .into_iter()
            .rfind(|request| request.run_id == run)
            .expect("the run started");
        assert!(self.runner.complete_attempt(&request.attempt_id, script));
    }

    /// Waits until `run` is in `state` in its attempt `number`.
    async fn until(&self, run: &str, number: u32, state: &str) {
        let start = Instant::now();
        loop {
            let runs = self.runs().await;
            let found = runs.iter().find(|item| item.run_id == run);
            if found.is_some_and(|run| run.latest_attempt == number && run.state == state) {
                return;
            }
            assert!(start.elapsed() < Duration::from_secs(45), "{found:#?}");
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }

    /// Runs `run` again as attempt `number` and ends that with `script`, in `state`.
    async fn again(&self, run: &str, number: u32, script: FakeScript, state: &str) {
        ci_ledger_handle(&self.forge.client, &self.repo_id, None)
            .expect("ledger")
            .send(RerunCiRun {
                run_id: run.to_owned(),
                requested_by: "acct_owner".into(),
            })
            .await
            .expect("runs again");
        self.until(run, number, "running").await;
        self.end(run, script);
        self.until(run, number, state).await;
    }

    /// Every issue, newest first, once there are `count` and `done` holds for the newest.
    async fn issues(&self, count: usize, done: impl Fn(&Value) -> bool) -> Vec<Value> {
        let list = format!("/-/api/tree/{}/-/extensions/{ISSUES}/tools/list", self.repo);
        let start = Instant::now();
        loop {
            let (status, listed) = self.forge.post(&list, json!({"state": "all"})).await;
            let issues = listed["issues"].as_array().cloned().unwrap_or_default();
            if issues.len() == count && issues.first().is_some_and(&done) {
                return issues;
            }
            assert!(
                start.elapsed() < Duration::from_secs(45),
                "{status} {listed:#}"
            );
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }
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
        let events = lines
            .iter()
            .map(|line| {
                json!({ "category": { "type": "Task", "data": { "event": "Output", "data": {
                    "name": task, "stream": "stdout", "content": line } } } })
            })
            .collect();
        self.record(run, seq, events).await;
    }

    async fn record(&self, run: &CiRunSummary, seq: i64, events: Vec<Value>) {
        let request = self
            .runner
            .create_calls()
            .into_iter()
            .find(|request| request.run_id == run.run_id)
            .expect("the run started");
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
                &format!(
                    "/-/api/tree/{}/-/extensions/{EXTENSION}/tools/{tool}",
                    self.repo
                ),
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
        for node in [
            format!("{}/-", self.repo),
            format!("{}/-/projects/web", self.repo),
        ] {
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
#[ignore = "needs TARTAN_CUENV_BUILD_PACKAGE, TARTAN_ISSUES_PACKAGE, the module source and a Rivet engine; run scripts/e2e.sh"]
async fn a_pipeline_starts_on_its_schedule_or_when_asked() {
    let (world, version) = World::start().await;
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

    // Keep the failing tail across the 5,000-line retention boundary.
    let long = (1..=8607).map(|i| format!("line {i}")).collect::<Vec<_>>();
    for (index, chunk) in long.chunks(300).enumerate() {
        world
            .print(&released[0], index as i64 + 2, "long", chunk)
            .await;
    }
    let shown = world.printed(&released[0], "long", 8607).await;
    assert_eq!(shown.len(), 200);
    assert_eq!(shown[0]["line"], "line 1");
    assert_eq!(shown[99]["line"], "line 100");
    assert_eq!(shown[100]["line"], "line 8508");
    assert_eq!(shown[199]["line"], "line 8607");
    for limit in [1, 3, 2000] {
        let (status, found) = world
            .tool(
                "tasks",
                json!({"run_id": released[0].run_id, "task": "long", "lines": limit}),
            )
            .await;
        assert_eq!(status, 200);
        let section = &found["output"][0];
        assert_eq!(section["omitted"], 8607 - limit);
        assert_eq!(
            section["gaps"],
            json!([{"after": limit / 2, "lines": 8607 - limit}])
        );
        assert_eq!(section["lines"][limit as usize - 1]["line"], "line 8607");
    }
    assert_eq!(world.printed(&released[0], "build", 2).await.len(), 2);

    // Diagnostics come from the runner, on the same ordered attempt stream.
    let memory = json!({"source":{"target":"tartan::bootstrap"},
        "category":{"type":"TartanRunner","data":{"event":"Memory",
        "data":{"minimum_available_kib":1536, "oom_kills":2}}}});
    world
        .record(
            &released[0],
            long.chunks(300).count() as i64 + 2,
            vec![memory],
        )
        .await;
    let id = &released[0].run_id;
    let stats = world
        .forge
        .until(
            "memory observations",
            async || world.tool("tasks", json!({"run_id":id})).await.1,
            |v| v["attempt"]["oom_kills"] == 2,
        )
        .await;
    assert_eq!(stats["attempt"]["minimum_available_kib"], 1536);
    let (status, page) = world
        .forge
        .post(
            &format!(
                "/-/api/tree/{}/-/extensions/{EXTENSION}/render/build",
                world.repo
            ),
            json!({"route":id}),
        )
        .await;
    assert_eq!(status, 200, "{page}");
    assert!(page.to_string().contains("1536 KiB"));
    assert!(page.to_string().contains("The runner ran out of memory"));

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

    let world = world.in_new_repo(ALERTS).await;
    inputs_and_failing_schedules(&world, &version).await;
    world.forge.stop().await;
}

/// A start takes the inputs its pipeline declares, a push gets their defaults, and Issues keeps one
/// issue for a schedule that fails.
async fn inputs_and_failing_schedules(world: &World, version: &str) {
    let issues = package("TARTAN_ISSUES_PACKAGE");
    world.forge.publish(&issues, &issues.manifest.raw).await;
    let installed = format!(
        "package tartan\n\nextensions: {{\n\t\"{EXTENSION}\": {{\n\t\tversion: \"{version}\"\n\t\tsettings: scheduleIssues: true\n\t}}\n\t\"{ISSUES}\": {{\n\t\tversion: \"{}\"\n\t\tsettings: {{}}\n\t}}\n}}\n",
        issues.manifest.version
    );
    // The second push starts what the first one declared.
    let mut sha = String::new();
    for _ in 0..2 {
        sha = world
            .forge
            .push_files(
                ALERTS,
                &[
                    ("cue.mod/module.cue", MODULE),
                    ("web/env.cue", WITH_INPUTS),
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
            .insert(ALERTS.into(), sha.clone());
        world
            .forge
            .until_installed(
                ALERTS,
                &[
                    &format!("{EXTENSION}@{version}"),
                    &format!("{ISSUES}@{}", issues.manifest.version),
                ],
            )
            .await;
        world.pipeline("release", |_| true).await;
    }

    // A push gets the defaults.
    let pushed = world.started("release", &sha).await;
    let track = |value: &str| BTreeMap::from([("track".to_owned(), value.to_owned())]);
    assert_eq!(pushed[0].inputs, track("internal"));
    assert_eq!(world.request(&pushed[0]).inputs, track("internal"));

    // The page and the tool say what each pipeline takes.
    let release = world.pipeline("release", |_| true).await;
    assert_eq!(release["inputs"][0]["name"], "track", "{release:#}");
    assert_eq!(release["inputs"][0]["default"], "internal");
    let deploy = world.pipeline("deploy", |_| true).await;
    assert!(
        deploy["inputs_problem"]
            .as_str()
            .is_some_and(|problem| problem.contains("environment")),
        "{deploy:#}"
    );
    let render = format!("/-/api/tree/{ALERTS}/-/extensions/{EXTENSION}/render/run");
    let form = world
        .forge
        .ok(&render, json!({"route": "pipelines/web/release"}))
        .await;
    assert!(form.to_string().contains("Google Play track"), "{form:#}");

    // What the declaration doesn't allow is refused with the input's name.
    for (pipeline, inputs, named) in [
        ("release", json!({"track": "internal; rm -rf /"}), "track"),
        ("release", json!({"trak": "beta"}), "trak"),
        ("release", json!({"dry-run": "maybe"}), "dry-run"),
        ("announce", json!({}), "to"),
        ("deploy", json!({}), "target"),
    ] {
        let (status, body) = world
            .tool(
                "start",
                json!({"project": "web", "pipeline": pipeline, "inputs": inputs}),
            )
            .await;
        assert_eq!(status, 400, "{pipeline} {inputs}: {body}");
        assert!(body.to_string().contains(named), "{pipeline}: {body}");
    }

    // The form's fields, as the web sends them.
    let start = format!("/-/api/tree/{ALERTS}/-/extensions/{EXTENSION}/actions/start");
    world
        .forge
        .ok(
            &start,
            json!({"payload": {
                "project": "web", "pipeline": "release", "fields": ["dry-run", "track"],
                "input_0": true, "input_1": "beta",
            }}),
        )
        .await;
    let release = world
        .pipeline("release", |found| found["last_start"]["run_id"].is_string())
        .await;
    let run_id = release["last_start"]["run_id"].as_str().expect("a run");
    world.until(run_id, 1, "running").await;
    let runs = world.runs().await;
    let chosen = runs.iter().find(|run| run.run_id == run_id).expect("it");
    let mut inputs = track("beta");
    inputs.insert("dry-run".into(), "true".into());
    assert_eq!(chosen.inputs, inputs);
    assert_eq!(world.request(chosen).inputs, inputs);
    let (_, shown) = world.tool("get", json!({"run_id": run_id})).await;
    assert_eq!(shown["build"]["run"]["inputs"]["track"], "beta");

    // Running it again uses the same values.
    let failure = || FakeScript::TaskFailure {
        exit_code: 1,
        report_bytes: None,
    };
    world.end(run_id, failure());
    world.until(run_id, 1, "failed").await;
    world.again(run_id, 2, failure(), "failed").await;
    let again = world.runner.create_calls();
    let again = again.iter().rfind(|request| request.run_id == run_id);
    assert_eq!(again.expect("it ran again").inputs, inputs);

    // A schedule that fails gets an issue; the person's failed run above got none.
    let nightly = world.started("nightly", &sha).await;
    let nightly = &nightly.last().expect("a run").run_id;
    world.end(nightly, failure());
    let open = world.issues(1, |issue| issue["state"] == "open").await;
    assert_eq!(open[0]["author"]["name"], "Cuenv Build", "{open:#?}");
    assert_eq!(
        open[0]["title"],
        "Scheduled pipeline web / nightly is failing"
    );
    let number = open[0]["number"].clone();
    let get = format!("/-/api/tree/{ALERTS}/-/extensions/{ISSUES}/tools/get");
    let issue = world.forge.ok(&get, json!({"number": number})).await;
    assert!(
        issue["issue"]["body"]
            .as_str()
            .is_some_and(|body| body.contains(&format!("/{ALERTS}/-/x/{EXTENSION}/{nightly}"))),
        "{issue:#}"
    );

    // Failing again adds nothing within the day, and passing closes it.
    world.again(nightly, 2, failure(), "failed").await;
    world
        .again(nightly, 3, FakeScript::default(), "passed")
        .await;
    world.issues(1, |issue| issue["state"] == "closed").await;
    let issue = world.forge.ok(&get, json!({"number": number})).await;
    let comments = issue["comments"].as_array().expect("comments");
    assert_eq!(comments.len(), 1, "{issue:#}");
    assert!(
        comments[0]["body"]
            .as_str()
            .is_some_and(|body| body.contains("passed on"))
    );

    // The next failure is a new issue.
    world.again(nightly, 4, failure(), "failed").await;
    world.issues(2, |issue| issue["state"] == "open").await;
}
