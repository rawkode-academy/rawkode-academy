//! A pipeline that names an environment starts only once the repository's Environments extension
//! lets it: nothing starts without the extension, only the named branches may use it, one run of a
//! pipeline is in it at a time, a person approves where they have to, and only then does the run
//! get the environment's network access and its name in its identity.
//!
//! Needs `RIVET_ENGINE_BINARY_PATH`, `TARTAN_ENVIRONMENTS_PACKAGE`, `TARTAN_MODULE_SOURCE` and
//! `CUE_BIN` (see `scripts/e2e.sh`).

mod common;

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::{Forge, package};
use serde_json::{Value, json};
use tartan_forge::ci::registry::identity_secret;
use tartan_forge::ci::{CreateInstanceRequest, FakeRunnerBackend, FakeScript};
use tartan_forge::{
    CancelCiRun, CiAttemptView, GetCiRun, IdentifyAttempt, IdentifyAttemptReply, ListCiRuns,
    ReconcileCi, RerunCiRun, ci_ledger_handle,
};

const EXTENSION: &str = "environments.tartan.rawkode.academy";
const REPO: &str = "acme/mono";
const MODULE: &str = "module: \"example.com/mono\"\nlanguage: version: \"v0.14.1\"\n";

const PIPELINES: &str = r#"package cuenv

name: "web"
ci: {
	providers: ["tartan"]
	pipelines: {
		deploy: environment: "production"
		guarded: {
			environment: "guarded"
			when: {
				branch: "main"
				manual: track: default: "internal"
			}
		}
	}
}
"#;

const RULES: &str = r#"package tartan

extensions: "environments.tartan.rawkode.academy": {
	version: "0.2.0"
	settings: environments: {
		production: hosts: ["api.example.com"]
		guarded: approval: true
	}
}
"#;

struct World {
    forge: Forge,
    runner: Arc<FakeRunnerBackend>,
    repo_id: String,
}

impl World {
    async fn push(&self, rules: Option<&str>) -> String {
        let mut files = vec![("cue.mod/module.cue", MODULE), ("web/env.cue", PIPELINES)];
        files.extend(rules.map(|rules| ("tartan.cue", rules)));
        self.forge.push_files(REPO, &files).await
    }

    /// The last attempt at `pipeline` for `sha` on main, once the ledger followed up and `done` holds.
    async fn until(
        &self,
        pipeline: &str,
        sha: &str,
        done: impl Fn(&CiAttemptView) -> bool,
    ) -> CiAttemptView {
        let ledger = ci_ledger_handle(&self.forge.client, &self.repo_id, None).expect("ledger");
        let start = Instant::now();
        loop {
            ledger
                .send(ReconcileCi {
                    sync_repo_events: true,
                })
                .await
                .expect("reconciles");
            let runs = ledger
                .send(ListCiRuns::default())
                .await
                .expect("lists runs");
            let mut last = None;
            if let Some(run) = runs.iter().find(|run| {
                run.pipeline_name == pipeline
                    && run.head_sha == sha
                    && run.ref_name == "refs/heads/main"
            }) {
                let detail = ledger
                    .send(GetCiRun {
                        run_id: run.run_id.clone(),
                    })
                    .await
                    .expect("reads")
                    .expect("the run");
                last = detail.attempts.into_iter().next();
            }
            if let Some(attempt) = last.as_ref().filter(|attempt| done(attempt)) {
                return attempt.clone();
            }
            assert!(
                start.elapsed() < Duration::from_secs(45),
                "{pipeline} at {sha}: {last:#?}"
            );
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }

    async fn until_held(&self, pipeline: &str, sha: &str, why: &str) -> CiAttemptView {
        self.until(pipeline, sha, |attempt| {
            attempt.state == "queued" && attempt.summary.as_deref().is_some_and(|s| s.contains(why))
        })
        .await
    }

    async fn until_state(&self, pipeline: &str, sha: &str, state: &str) -> CiAttemptView {
        self.until(pipeline, sha, |attempt| attempt.state == state)
            .await
    }

    fn request(&self, attempt: &CiAttemptView) -> CreateInstanceRequest {
        self.runner
            .create_calls()
            .into_iter()
            .find(|request| request.attempt_id == attempt.attempt_id)
            .expect("the attempt started")
    }

    /// The environment in the identity a running attempt gets.
    async fn identified_in(&self, attempt: &CiAttemptView) -> Option<String> {
        let secret = identity_secret(&attempt.attempt_id, &self.request(attempt).lease_token);
        let reply = ci_ledger_handle(&self.forge.client, &self.repo_id, None)
            .expect("ledger")
            .send(IdentifyAttempt {
                attempt_id: attempt.attempt_id.clone(),
                secret,
            })
            .await
            .expect("answers");
        match reply {
            IdentifyAttemptReply::Job(job) => job.environment,
            other => panic!("no identity: {other:?}"),
        }
    }

    fn pass(&self, attempt: &CiAttemptView) {
        assert!(
            self.runner
                .complete_attempt(&attempt.attempt_id, FakeScript::default())
        );
    }

    async fn decide(&self, token: &str, action: &str, attempt: &CiAttemptView) -> (u16, String) {
        let answer = self
            .forge
            .http
            .post(format!(
                "{}/-/api/tree/{REPO}/-/extensions/{EXTENSION}/actions/{action}",
                self.forge.base
            ))
            .bearer_auth(token)
            .json(&json!({"payload": {"attempt": attempt.attempt_id}}))
            .send()
            .await
            .expect("answers");
        (
            answer.status().as_u16(),
            answer.text().await.unwrap_or_default(),
        )
    }

    /// Pushes to main and waits until its deploy runs.
    async fn deploys(&self) -> (String, CiAttemptView) {
        let sha = self.push(Some(RULES)).await;
        let running = self.until_state("deploy", &sha, "running").await;
        (sha, running)
    }

    /// Ends an attempt that runs, as `script` says.
    fn end(&self, attempt: &CiAttemptView, script: FakeScript) {
        assert!(self.runner.complete_attempt(&attempt.attempt_id, script));
    }

    /// What a started attempt is compared with: a commit, or why with none.
    fn compared(&self, attempt: &CiAttemptView) -> Result<String, String> {
        let request = self.request(attempt);
        request
            .base_sha
            .ok_or_else(|| request.no_base_reason.expect("a reason"))
    }

    /// The Environments `list` tool, once `done` holds: the extension hears of runs a little later.
    async fn listed(&self, done: impl Fn(&Value) -> bool) -> Value {
        let route = format!("/-/api/tree/{REPO}/-/extensions/{EXTENSION}/tools/list");
        let start = Instant::now();
        loop {
            let listed = self
                .forge
                .ok(&route, json!({"environment": "production"}))
                .await;
            if done(&listed) {
                return listed;
            }
            assert!(start.elapsed() < Duration::from_secs(45), "{listed:#}");
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs TARTAN_ENVIRONMENTS_PACKAGE, the module source and a Rivet engine; run scripts/e2e.sh"]
async fn a_run_starts_in_an_environment_only_when_it_may() {
    let runner = Arc::new(FakeRunnerBackend::new());
    runner.set_default_script(FakeScript::Hanging);
    let forge = Forge::start_with_runner("environments", runner.clone()).await;
    let environments = package("TARTAN_ENVIRONMENTS_PACKAGE");
    forge
        .publish(&environments, &environments.manifest.raw)
        .await;
    forge
        .ok("/-/api/tree", json!({"kind": "group", "slug": "acme"}))
        .await;
    let repo = forge
        .ok("/-/api/tree/acme", json!({"kind": "repo", "slug": "mono"}))
        .await;
    let everything = |reason: &str| Err(reason.to_owned());
    let world = World {
        repo_id: repo["id"].as_str().expect("id").to_owned(),
        runner,
        forge,
    };

    // Discovery finds the project, and nothing decides about its environments yet.
    world.push(None).await;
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
    let first = world.push(None).await;
    let held = world.until_held("deploy", &first, "no extension").await;
    assert_eq!(held.environment.as_deref(), Some("production"));
    assert!(world.runner.create_calls().is_empty());

    // The rules start it, with the hosts and the identity of its environment.
    let ruled = world.push(Some(RULES)).await;
    let running = world.until_state("deploy", &ruled, "running").await;
    assert_eq!(running.environment.as_deref(), Some("production"));
    assert_eq!(running.summary, None);
    assert_eq!(
        world.request(&running).extra_hosts,
        BTreeSet::from(["api.example.com".to_owned()])
    );
    assert_eq!(
        world.identified_in(&running).await.as_deref(),
        Some("production")
    );
    assert_eq!(world.compared(&running), everything("never_deployed"));

    // The next one waits for it, and a branch that the rules leave out never starts.
    let next = world.push(Some(RULES)).await;
    let waits = world
        .until_held("deploy", &next, &format!("waits for {}", &ruled[..7]))
        .await;
    world
        .forge
        .push_ref(REPO, "refs/heads/topic", &"0".repeat(40), &next)
        .await;
    let ledger = ci_ledger_handle(&world.forge.client, &world.repo_id, None).expect("ledger");
    let start = Instant::now();
    loop {
        ledger
            .send(ReconcileCi {
                sync_repo_events: true,
            })
            .await
            .expect("reconciles");
        let runs = ledger.send(ListCiRuns::default()).await.expect("lists");
        if runs
            .iter()
            .any(|run| run.ref_name == "refs/heads/topic" && run.state == "cancelled")
        {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(45), "{runs:#?}");
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    world.pass(&running);
    let second = world.until_state("deploy", &next, "running").await;
    assert_eq!(second.attempt_id, waits.attempt_id);
    // It is compared with the deploy it waited for, which had not passed when it was pushed. A
    // commit that reverts that deploy would find nothing to do otherwise.
    assert_eq!(world.compared(&second), Ok(ruled.clone()));
    world.pass(&second);
    world.until_state("deploy", &next, "passed").await;
    let listed = world
        .listed(|listed| listed["live"][0]["sha"] == next.as_str())
        .await;
    assert_eq!(
        listed["live"].as_array().map(Vec::len),
        Some(1),
        "{listed:#}"
    );

    // Running the earlier commit's deploy again takes it back.
    let identity = &world.forge.identity;
    let owner = common::account(&world.forge.base, &identity.devnet, &identity.owner).await;
    ledger
        .send(RerunCiRun {
            run_id: running.run_id.clone(),
            requested_by: owner.clone(),
        })
        .await
        .expect("runs again");
    let again = world.until_state("deploy", &ruled, "running").await;
    assert_eq!(again.attempt_number, 2);
    assert_eq!(world.request(&again).head_sha, ruled);
    assert_eq!(world.compared(&again), everything("run_again"));
    world.pass(&again);
    world.until_state("deploy", &ruled, "passed").await;
    world
        .listed(|listed| {
            listed["live"][0]["sha"] == ruled.as_str()
                && listed["live"][0]["requested_by"] == owner.as_str()
        })
        .await;

    // A person lets a guarded run start. A token can't, whatever its rights.
    let guarded = world
        .until_held("guarded", &next, "waits for approval")
        .await;
    world.listed(|_| true).await;
    // Whoever approves it sees the values that the run has.
    world
        .forge
        .until(
            "the run's inputs",
            async || {
                let tab =
                    format!("/-/api/tree/{REPO}/-/extensions/{EXTENSION}/render/environments");
                world.forge.ok(&tab, json!({})).await
            },
            |tab| tab.to_string().contains("track: internal"),
        )
        .await;
    let (status, body) = world.decide(&world.forge.token, "approve", &guarded).await;
    assert_eq!(status, 403, "{body}");
    let person = common::cli_session(&world.forge, &world.forge.identity.owner).await;
    let (status, body) = world.decide(&person, "approve", &guarded).await;
    assert_eq!(status, 200, "{body}");
    let started = world.until_state("guarded", &next, "running").await;
    assert_eq!(started.environment.as_deref(), Some("guarded"));
    assert!(world.request(&started).extra_hosts.is_empty());
    let (status, body) = world.decide(&person, "reject", &guarded).await;
    assert_eq!(status, 409, "{body}");
    world.pass(&started);
    world.until_state("guarded", &next, "passed").await;

    let rejected = world.push(Some(RULES)).await;
    let waits = world
        .until_held("guarded", &rejected, "waits for approval")
        .await;
    let start = Instant::now();
    loop {
        // The extension hears of the run a moment after the ledger holds it.
        let (status, body) = world.decide(&person, "reject", &waits).await;
        if status == 200 {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(20), "{status} {body}");
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    let ended = world.until_state("guarded", &rejected, "cancelled").await;
    assert_eq!(
        ended.failure_reason.as_deref(),
        Some("rejected for guarded")
    );
    // The push after an earlier commit was deployed again is compared with that commit.
    let running = world.until_state("deploy", &rejected, "running").await;
    assert_eq!(world.compared(&running), Ok(ruled));
    world.pass(&running);
    world.until_state("deploy", &rejected, "passed").await;

    // Pushes that change nothing in the project are each compared with the last real deploy, so
    // cuenv finds nothing to do.
    let mut idle = Vec::new();
    for _ in 0..2 {
        let (sha, running) = world.deploys().await;
        assert_eq!(world.compared(&running), Ok(rejected.clone()));
        world.end(&running, FakeScript::PassedNoWork);
        world.until_state("deploy", &sha, "passed_no_work").await;
        idle.push((sha, running.run_id));
    }

    // Running one of them again deploys it.
    let (sha, run_id) = idle.pop().expect("two");
    ledger
        .send(RerunCiRun {
            run_id,
            requested_by: owner.clone(),
        })
        .await
        .expect("runs again");
    let again = world.until_state("deploy", &sha, "running").await;
    assert_eq!(world.compared(&again), everything("run_again"));
    world.pass(&again);
    world.until_state("deploy", &sha, "passed").await;

    // Nobody knows what a deploy that failed or was cancelled left behind.
    let (failed, running) = world.deploys().await;
    assert_eq!(world.compared(&running), Ok(sha));
    let failure = FakeScript::TaskFailure {
        exit_code: 1,
        report_bytes: None,
    };
    world.end(&running, failure);
    world.until_state("deploy", &failed, "failed").await;
    let (cancelled, running) = world.deploys().await;
    assert_eq!(world.compared(&running), everything("last_deploy_unclear"));
    ledger
        .send(CancelCiRun {
            run_id: running.run_id.clone(),
            requested_by: owner,
            reason: None,
        })
        .await
        .expect("cancels");
    world.until_state("deploy", &cancelled, "cancelled").await;
    let (last, running) = world.deploys().await;
    assert_eq!(world.compared(&running), everything("last_deploy_unclear"));
    world.pass(&running);
    world.until_state("deploy", &last, "passed").await;
    world.forge.stop().await;
}
