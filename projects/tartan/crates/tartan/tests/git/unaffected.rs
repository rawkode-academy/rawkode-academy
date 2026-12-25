//! Runs with nothing to do, through the real stack: Cuenv Build keeps what a tested commit's machine
//! says the pipeline reads, compares later pushes with that commit, and shows how its answers turn
//! out. While it watches, every run gets its machine. While it skips, one with nothing to do passes.

use std::path::Path;
use std::time::Instant;

use reqwest::Client;
use serde_json::{Value, json};
use tartan::SyncReport;
use tartan_forge::ci::registry::result_secret;
use tartan_forge::ci::{FakeRunnerBackend, FakeScript};

use super::pulls::World;
use super::{DEADLINE, api, common, token};

const ID: &str = "cuenv-build.tartan.rawkode.academy";
const REPO: &str = "/-/api/tree/acme/checks/-";

fn config(mode: &str) -> String {
    format!(
        r#"package tartan
extensions: "{ID}": {{
	version: "0.10.0"
	settings: unaffected: default: default: "{mode}"
}}
"#
    )
}

fn event(name: &str, data: Value) -> Value {
    json!({"category": {"type": "Ci", "data": {"event": name, "data": data}}})
}

struct Checks<'a> {
    world: World<'a>,
    runner: &'a FakeRunnerBackend,
}

impl Checks<'_> {
    /// Pushes `file` to `branch` and returns the commit. Its machine waits for [`Self::ends`].
    async fn push(&self, branch: &str, file: &str, text: &str) -> String {
        let sha = self.world.commit(file, text, "change").await;
        self.runner.script_for_head(&sha, FakeScript::Hanging);
        self.world.push(&format!("HEAD:refs/heads/{branch}")).await;
        sha
    }

    /// The machine of `sha` reports what the pipeline reads and that it selected `tasks`, and ends
    /// as `script` says. Returns the run once Cuenv Build knows it ended.
    async fn ends(&self, sha: &str, tasks: &[&str], script: FakeScript) -> Value {
        let start = Instant::now();
        let request = loop {
            let calls = self.runner.create_calls();
            if let Some(call) = calls.into_iter().find(|call| call.head_sha == sha) {
                break call;
            }
            assert!(start.elapsed() < DEADLINE, "{sha} never started");
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        };
        let mut events = vec![event(
            "PipelineReads",
            json!({"project": ".", "pipeline": "default", "manifest": {
                "format": 1, "cuenv_version": "0.94.0",
                "paths": ["cue.mod", "cue.mod/**", "crates/**", "tartan.cue"],
                "cue_directories": [""],
            }}),
        )];
        if !tasks.is_empty() {
            let tasks: Vec<Value> = tasks
                .iter()
                .map(|name| json!({"name": name, "selected": true}))
                .collect();
            events.push(event("PipelinePlanned", json!({"tasks": tasks})));
        }
        let taken = self
            .world
            .http
            .post(format!(
                "{}/-/ci/attempts/{}/events",
                self.world.base, request.attempt_id
            ))
            .bearer_auth(result_secret(&request.attempt_id, &request.lease_token))
            .json(&json!({"seq": 1, "events": events}))
            .send()
            .await
            .expect("answers");
        assert_eq!(taken.status().as_u16(), 204);
        assert!(self.runner.complete_attempt(&request.attempt_id, script));
        self.ended(sha).await
    }

    /// The run of `sha` once it ended.
    async fn ended(&self, sha: &str) -> Value {
        let start = Instant::now();
        loop {
            let listed = self.world.tool("list", json!({"sha": sha})).await;
            let row = &listed["builds"][0];
            if let Some(state) = row["state"].as_str()
                && !["queued", "dispatching", "running"].contains(&state)
            {
                let got = self.world.tool("get", json!({"run_id": row["run_id"]}));
                return got.await["build"]["run"].clone();
            }
            assert!(start.elapsed() < DEADLINE, "{sha} never ended: {listed}");
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        }
    }

    /// The numbers of the one pipeline, once `done` holds.
    async fn numbers(&self, done: impl Fn(&Value) -> bool) -> Value {
        let start = Instant::now();
        loop {
            let watched = self.world.tool("unaffected", json!({})).await["pipelines"][0].take();
            if done(&watched["numbers"]) {
                return watched;
            }
            assert!(start.elapsed() < DEADLINE, "never: {watched:#}");
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        }
    }

    async fn page(&self, slot: &str, route: &str) -> String {
        let path = format!("{REPO}/extensions/{ID}/render/{slot}");
        api(
            self.world.http,
            self.world.base,
            &path,
            json!({"route": route}),
        )
        .await
        .to_string()
    }
}

/// What Cuenv Build based its answer about `run` on.
fn evidence(run: &Value) -> &Value {
    let answers = run["selection"]["answers"].as_array().expect("answers");
    assert_eq!(answers.len(), 1, "{run:#}");
    &answers[0]["evidence"]
}

pub(super) async fn unaffected(
    http: &Client,
    base: &str,
    dir: &Path,
    runner: &FakeRunnerBackend,
    sync: impl AsyncFn(&common::ModuleSource) -> SyncReport,
) {
    let modules = common::ModuleSource::default();
    modules.add_extension_modules();
    let package = common::package("TARTAN_CUENV_BUILD_PACKAGE");
    modules.publish(&package, &package.manifest.raw, None).await;
    let report = sync(&modules).await;
    assert!(
        report.registered.contains(&format!("{ID}@0.10.0")),
        "{report:?}"
    );
    let work = dir.join("checks");
    for part in ["cue.mod", "crates"] {
        std::fs::create_dir_all(work.join(part)).expect("create work directory");
    }
    let created = api(
        http,
        base,
        "/-/api/tree/acme",
        json!({"kind": "repo", "slug": "checks"}),
    )
    .await;
    let checks = Checks {
        world: World {
            extension: ID,
            repo: REPO,
            http,
            base,
            work: &work,
            url: created["clone_url"].as_str().expect("clone URL").to_owned(),
            auth: format!("http.extraHeader=Authorization: Bearer {}", token()),
        },
        runner,
    };
    let world = &checks.world;
    let fails = || FakeScript::TaskFailure {
        exit_code: 1,
        report_bytes: None,
    };
    world.git(&["init", "--quiet", "-b", "main"]).await;
    std::fs::write(work.join("cue.mod/module.cue"), common::PLAIN_MODULE).expect("write module");
    std::fs::write(work.join("crates/lib.rs"), "works\n").expect("write code");

    // A machine tests the first commit and says what the pipeline reads.
    let tested = checks.push("main", "tartan.cue", &config("watch")).await;
    world.installed().await;
    let first = checks.ends(&tested, &["rust"], FakeScript::default()).await;
    assert_eq!(first["state"], "passed");

    // The next commit breaks the code. A branch from it changes only docs, and then only the
    // README: both are compared with the tested commit, so the tests run.
    let broken = checks.push("main", "crates/lib.rs", "broken\n").await;
    checks.ends(&broken, &["rust"], fails()).await;
    world.git(&["checkout", "--quiet", "-b", "docs"]).await;
    for file in ["docs.md", "README.md"] {
        let sha = checks.push("docs", file, "words\n").await;
        let run = checks.ends(&sha, &["rust"], fails()).await;
        assert_eq!(run["base_sha"], tested.as_str());
        let evidence = evidence(&run);
        assert_eq!(evidence["proposal"], "machine", "{evidence:#}");
        assert_eq!(evidence["reason"], "changed");
        assert_eq!(evidence["detail"], "crates/lib.rs");
        assert_eq!(evidence["base_run_id"], first["run_id"]);
    }

    // Main works again as it did. That commit has nothing to do, and still gets its machine.
    world.git(&["checkout", "--quiet", "main"]).await;
    let fixed = checks.push("main", "crates/lib.rs", "works\n").await;
    let run = checks.ends(&fixed, &[], FakeScript::PassedNoWork).await;
    assert_eq!(evidence(&run)["proposal"], "nothing_to_do", "{run:#}");
    assert!(evidence(&run)["manifest"].is_string());

    // A new CUE file beside those that were read may change anything.
    world.git(&["checkout", "--quiet", "-b", "cue"]).await;
    let sha = checks.push("cue", "extra.cue", "package other\n").await;
    let run = checks.ends(&sha, &["rust"], FakeScript::default()).await;
    assert_eq!(evidence(&run)["detail"], "extra.cue", "{run:#}");

    // Here cuenv ran a task that the answer didn't expect: the page shows it, with both commits.
    world.git(&["checkout", "--quiet", "main"]).await;
    world.git(&["checkout", "--quiet", "-b", "hidden"]).await;
    let hidden = checks
        .push("hidden", "hidden.txt", "read by a task\n")
        .await;
    checks.ends(&hidden, &["secret-input"], fails()).await;
    let watched = checks.numbers(|numbers| numbers["wrong"] == 1).await;
    let numbers = &watched["numbers"];
    assert_eq!(numbers["mode"], "watch");
    assert_eq!(numbers["proposed"], 2, "{numbers:#}");
    assert_eq!(numbers["confirmed"], 1);
    assert_eq!(numbers["missed"], 0);
    assert_eq!(numbers["unanswered"], 0);
    let wrong = &watched["recent"][0];
    assert_eq!(wrong["verdict"], "wrong", "{watched:#}");
    assert_eq!(wrong["head_sha"], hidden.as_str());
    assert_eq!(wrong["base_sha"], tested.as_str());
    assert_eq!(wrong["tasks"], json!(["secret-input"]));
    let page = checks.page("unaffected-page", "unaffected").await;
    assert!(page.contains("secret-input"), "{page}");

    // Once the setting says to skip, such a run passes without a machine, but for one in ten.
    world.git(&["checkout", "--quiet", "main"]).await;
    let skips = checks.push("main", "tartan.cue", &config("skip")).await;
    checks.ends(&skips, &["rust"], FakeScript::default()).await;
    checks
        .numbers(|numbers| numbers["mode"] == "skip" && numbers["since_ms"].is_i64())
        .await;
    let mut skipped = None;
    for n in 0..8 {
        let branch = format!("words-{n}");
        world.git(&["checkout", "--quiet", "-b", &branch]).await;
        let sha = world.commit("words.md", &format!("{n}\n"), "words").await;
        world.push(&branch).await;
        let run = checks.ended(&sha).await;
        assert_eq!(evidence(&run)["proposal"], "nothing_to_do", "{run:#}");
        if run["state"] == "passed_no_work" {
            assert!(runner.create_calls().iter().all(|c| c.head_sha != sha));
            skipped = Some(run);
            break;
        }
        assert_eq!(evidence(&run)["machine_because"], "sampled", "{run:#}");
    }
    let skipped = skipped.expect("not all eight are samples");
    let run_id = skipped["run_id"].as_str().expect("an id");
    let page = checks.page("build-page", run_id).await;
    let why = format!("nothing it reads changed since {}", &skips[..7]);
    assert!(page.contains(&why), "{page}");
}
