//! Before a push's runs join the queue, extensions may say that a run has nothing to do
//! (`ci.select`). Only a clear answer that comes in time lets a run pass without a machine: with no
//! extension, or one that fails, is too slow or says nothing, every run starts as before.
//!
//! Needs `RIVET_ENGINE_BINARY_PATH`, `TARTAN_FIXTURE_PACKAGE`, `TARTAN_MODULE_SOURCE` and
//! `CUE_BIN` (see `scripts/e2e.sh`).

mod common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use common::{Forge, package};
use serde_json::{Value, json};
use tartan_forge::ci::{FakeRunnerBackend, FakeScript};
use tartan_forge::{
    CiRunDetail, CiRunSummary, GetCiRun, ListCiRuns, ReconcileCi, RerunCiRun, ci_ledger_handle,
};

const REPO: &str = "acme/mono";
const MODULE: &str = "module: \"example.com/mono\"\nlanguage: version: \"v0.14.1\"\n";
const PIPELINES: &str = r#"package cuenv

name: "web"
ci: {
	providers: ["tartan"]
	pipelines: {
		test: {}
		deploy: environment: "production"
	}
}
"#;
const INSTALLED: &str = "package tartan\n\nextensions: \"tartan.fixture\": version: \"0.1.0\"\n";

struct World {
    forge: Forge,
    runner: Arc<FakeRunnerBackend>,
    repo_id: String,
}

impl World {
    async fn push_main(&self, config: Option<&str>) -> String {
        let mut files = vec![("cue.mod/module.cue", MODULE), ("web/env.cue", PIPELINES)];
        files.extend(config.map(|config| ("tartan.cue", config)));
        self.forge.push_files(REPO, &files).await
    }

    /// Pushes `sha` to a new branch or, with `old`, to one that is there.
    async fn push(&self, branch: &str, old: Option<&str>, sha: &str) {
        let none = "0".repeat(40);
        let ref_name = format!("refs/heads/{branch}");
        self.forge
            .push_ref(REPO, &ref_name, old.unwrap_or(&none), sha)
            .await;
    }

    async fn runs(&self) -> Vec<CiRunSummary> {
        ci_ledger_handle(&self.forge.client, &self.repo_id, None)
            .expect("ledger")
            .send(ListCiRuns::default())
            .await
            .expect("lists runs")
    }

    /// The `test` run of `sha` on `branch`, once the ledger followed up and `done` holds.
    async fn until(
        &self,
        branch: &str,
        sha: &str,
        done: impl Fn(&CiRunSummary) -> bool,
    ) -> CiRunSummary {
        let ledger = ci_ledger_handle(&self.forge.client, &self.repo_id, None).expect("ledger");
        let start = Instant::now();
        loop {
            ledger
                .send(ReconcileCi {
                    sync_repo_events: true,
                })
                .await
                .expect("reconciles");
            let found = self.runs().await.into_iter().find(|run| {
                run.pipeline_name == "test"
                    && run.head_sha == sha
                    && run.ref_name == format!("refs/heads/{branch}")
            });
            if let Some(run) = found.as_ref().filter(|run| done(run)) {
                return run.clone();
            }
            assert!(
                start.elapsed() < Duration::from_secs(45),
                "{branch} at {sha}: {found:#?}"
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    async fn until_state(&self, branch: &str, sha: &str, state: &str) -> CiRunSummary {
        self.until(branch, sha, |run| run.state == state).await
    }

    async fn detail(&self, run: &CiRunSummary) -> CiRunDetail {
        ci_ledger_handle(&self.forge.client, &self.repo_id, None)
            .expect("ledger")
            .send(GetCiRun {
                run_id: run.run_id.clone(),
            })
            .await
            .expect("reads")
            .expect("the run")
    }

    /// How many machines `run` has had.
    fn machines(&self, run: &CiRunSummary) -> usize {
        self.runner
            .create_calls()
            .iter()
            .filter(|request| request.run_id == run.run_id)
            .count()
    }
}

/// What the only extension that answered said about `run`.
fn said(run: &CiRunSummary) -> Value {
    let selection = serde_json::to_value(&run.selection).expect("encodes");
    let answers = selection["answers"].as_array().expect("answers");
    assert_eq!(answers.len(), 1, "{selection:#}");
    assert_eq!(answers[0]["extension"], "tartan.fixture");
    answers[0].clone()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs TARTAN_FIXTURE_PACKAGE, the module source and a Rivet engine; run scripts/e2e.sh"]
async fn a_run_passes_without_a_machine_only_on_a_clear_answer() {
    let runner = Arc::new(FakeRunnerBackend::new());
    let forge = Forge::start_with_runner("run-selection", runner.clone()).await;
    let fixture = package("TARTAN_FIXTURE_PACKAGE");
    let mut manifest = fixture.manifest.raw.clone();
    manifest["gates"] = json!(["ci.select"]);
    forge.publish(&fixture, &manifest).await;
    forge
        .ok("/-/api/tree", json!({"kind": "group", "slug": "acme"}))
        .await;
    let repo = forge
        .ok("/-/api/tree/acme", json!({"kind": "repo", "slug": "mono"}))
        .await;
    let mut world = World {
        repo_id: repo["id"].as_str().expect("id").to_owned(),
        runner,
        forge,
    };

    // Discovery finds the project.
    world.push_main(None).await;
    world
        .forge
        .until(
            "the project",
            async || {
                let route = format!("/-/api/tree/{REPO}/-/projects");
                world.forge.get(&route).await.1
            },
            |projects| projects[0]["name"] == "web",
        )
        .await;

    // With no extension nothing is asked, and a branch named for an answer starts.
    let first = world.push_main(None).await;
    let tested = world.until_state("main", &first, "passed").await;
    assert_eq!(tested.selection, None);
    world.push("nothing", None, &first).await;
    let run = world.until_state("nothing", &first, "passed").await;
    assert_eq!((run.selection.clone(), world.machines(&run)), (None, 1));

    // The extension hears of what a machine would get, and what it's compared with.
    let main = world.push_main(Some(INSTALLED)).await;
    world
        .forge
        .until(
            "the installation",
            async || json!(world.forge.installed(REPO).await),
            |installed| installed == &json!(["tartan.fixture@0.1.0"]),
        )
        .await;
    let tested = world.until_state("main", &main, "passed").await;
    world.push("watch", None, &main).await;
    let run = world.until_state("watch", &main, "passed").await;
    assert_eq!(world.machines(&run), 1);
    let answer = said(&run);
    assert!(answer.get("answer").is_none(), "{answer:#}");
    let asked = &answer["evidence"];
    assert_eq!(asked["run_id"], run.run_id.as_str());
    assert_eq!(asked["project"], "web");
    assert_eq!(asked["pipeline"], "test");
    assert_eq!(asked["sha"], main.as_str());
    assert_eq!(asked["baseline"]["sha"], main.as_str());
    assert_eq!(asked["baseline"]["run_id"], tested.run_id.as_str());
    assert!(asked["baseline"]["tested_at_ms"].is_i64(), "{asked:#}");
    for given in ["cuenv_pin", "runner_image", "policy_revision"] {
        assert!(asked[given].is_string(), "{given}: {asked:#}");
    }

    // A clear answer passes the run, with the reason, and no machine starts.
    world.push("nothing", Some(&first), &main).await;
    let run = world.until_state("nothing", &main, "passed_no_work").await;
    assert_eq!(world.machines(&run), 0);
    assert_eq!(said(&run)["answer"], "nothing_to_do");
    let attempt = world.detail(&run).await.attempts.remove(0);
    assert_eq!(attempt.summary.as_deref(), Some("the fixture says so"));

    // Somebody who runs it again gets a machine.
    let identity = &world.forge.identity;
    let owner = common::account(&world.forge.base, &identity.devnet, &identity.owner).await;
    ci_ledger_handle(&world.forge.client, &world.repo_id, None)
        .expect("ledger")
        .send(RerunCiRun {
            run_id: run.run_id.clone(),
            requested_by: owner,
        })
        .await
        .expect("runs again");
    let run = world.until_state("nothing", &main, "passed").await;
    assert_eq!(world.machines(&run), 1);

    // Any other answer, or none, starts one.
    for (branch, failed) in [("machine", false), ("fail", true), ("slow", true)] {
        world.push(branch, None, &main).await;
        let run = world.until_state(branch, &main, "passed").await;
        assert_eq!(world.machines(&run), 1, "{branch}");
        assert_eq!(said(&run)["failed"] == true, failed, "{branch}");
    }
    world.push("silent", None, &main).await;
    let run = world.until_state("silent", &main, "passed").await;
    assert_eq!((run.selection.clone(), world.machines(&run)), (None, 1));

    // A push that comes while the extension thinks replaces the run it thinks about.
    world.push("slow", Some(&main), &first).await;
    let waits = world.until_state("slow", &first, "queued").await;
    world.push("slow", Some(&first), &main).await;
    let replaced = world.until_state("slow", &first, "superseded").await;
    assert_eq!(world.machines(&waits), 0);
    world.until_state("slow", &main, "passed").await;
    let after = world.detail(&replaced).await;
    assert_eq!(after.run.state, "superseded");
    assert_eq!(after.run.selection, None);

    // A run that waited when the forge restarted starts, though its question got no answer.
    let newer = world.push_main(Some(INSTALLED)).await;
    world.until_state("main", &newer, "passed").await;
    world.push("slow", Some(&main), &newer).await;
    world.until_state("slow", &newer, "queued").await;
    world.forge.restart_actors().await;
    let run = world.until_state("slow", &newer, "passed").await;
    assert_eq!(world.machines(&run), 1);

    // While other runs hold every slot, one with nothing to do passes all the same.
    world.runner.script_for_head(&first, FakeScript::Hanging);
    for n in 0..10 {
        world.push(&format!("busy-{n}"), None, &first).await;
    }
    let start = Instant::now();
    while (world.runs().await.iter())
        .filter(|run| run.state == "running")
        .count()
        < 10
    {
        assert!(start.elapsed() < Duration::from_secs(45), "never full");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    world.push("silent", Some(&main), &newer).await;
    world.push("nothing", Some(&main), &newer).await;
    let run = world.until_state("nothing", &newer, "passed_no_work").await;
    assert_eq!(world.machines(&run), 0);
    world.until_state("silent", &newer, "queued").await;

    // Deploys are never asked about: what is live may not be what passed.
    for run in world.runs().await {
        assert!(
            run.pipeline_name == "test" || run.selection.is_none(),
            "{run:#?}"
        );
    }
}
