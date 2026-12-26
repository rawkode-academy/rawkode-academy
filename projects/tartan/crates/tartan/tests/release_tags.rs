//! A release tag follows an image of one pipeline: it moves once a run on main passed and the
//! repository holds everything the image uses, never goes back by accident, goes back when an
//! earlier run is repeated, and nobody but CI may tag that image.
//!
//! Needs `RIVET_ENGINE_BINARY_PATH`, `TARTAN_ENVIRONMENTS_PACKAGE`, `TARTAN_MODULE_SOURCE` and
//! `CUE_BIN` (see `scripts/e2e.sh`).

mod common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::Engine as _;
use common::{Forge, package};
use object_store::ObjectStoreExt as _;
use serde_json::{Value, json};
use tartan_forge::ci::registry::registry_grant;
use tartan_forge::ci::{FakeRunnerBackend, FakeScript};
use tartan_forge::{
    CiAttemptView, GetCiRun, ListCiRuns, ReadEvents, ReconcileCi, RerunCiRun, ci_ledger_handle,
    repo_handle,
};

const REPO: &str = "acme/mono";
const MODULE: &str = "module: \"example.com/mono\"\nlanguage: version: \"v0.14.1\"\n";
const MAIN: &str = "refs/heads/main";
const TOPIC: &str = "refs/heads/topic";

const PIPELINES: &str = r#"package cuenv

name: "web"
ci: {
	providers: ["tartan"]
	pipelines: {
		release: environment: "production"
		other: environment: "production"
	}
}
"#;

const RULES: &str = r#"package tartan

extensions: "environments.tartan.rawkode.academy": {
	version: "0.3.0"
	settings: environments: production: {
		branches: ["*"]
		tags: release: {project: "web", pipeline: "release", image: "deploy/settings"}
	}
}
"#;

fn digest_of(bytes: &[u8]) -> String {
    use sha2::Digest as _;
    format!("sha256:{}", hex::encode(sha2::Sha256::digest(bytes)))
}

struct World {
    forge: Forge,
    runner: Arc<FakeRunnerBackend>,
    repo_id: String,
}

impl World {
    async fn push(&self, rules: &str) -> String {
        let files = [
            ("cue.mod/module.cue", MODULE),
            ("web/env.cue", PIPELINES),
            ("tartan.cue", rules),
        ];
        self.forge.push_files(REPO, &files).await
    }

    async fn reconcile(&self) {
        ci_ledger_handle(&self.forge.client, &self.repo_id, None)
            .expect("ledger")
            .send(ReconcileCi {
                sync_repo_events: true,
            })
            .await
            .expect("reconciles");
    }

    /// The last attempt at `pipeline` for `sha` on `ref_name`, once `done` holds.
    async fn until(
        &self,
        (pipeline, ref_name, sha): (&str, &str, &str),
        done: impl Fn(&CiAttemptView) -> bool,
    ) -> CiAttemptView {
        let ledger = ci_ledger_handle(&self.forge.client, &self.repo_id, None).expect("ledger");
        let start = Instant::now();
        loop {
            self.reconcile().await;
            let runs = ledger.send(ListCiRuns::default()).await.expect("lists");
            let run = runs.iter().find(|run| {
                run.pipeline_name == pipeline && run.head_sha == sha && run.ref_name == ref_name
            });
            let mut last = None;
            if let Some(run) = run {
                let run_id = run.run_id.clone();
                let detail = ledger.send(GetCiRun { run_id }).await.expect("reads");
                last = detail.expect("the run").attempts.into_iter().next();
            }
            if let Some(attempt) = last.as_ref().filter(|attempt| done(attempt)) {
                return attempt.clone();
            }
            assert!(
                start.elapsed() < Duration::from_secs(45),
                "{pipeline} at {sha}: {last:#?}"
            );
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }

    async fn running(&self, sha: &str) -> CiAttemptView {
        self.until(("release", MAIN, sha), |a| a.state == "running")
            .await
    }

    /// Pushes to main and waits until its release runs.
    async fn release(&self) -> CiAttemptView {
        let sha = self.push(RULES).await;
        self.running(&sha).await
    }

    /// Pushes a one-layer image as `name:tag`: the status, and the manifest's digest.
    async fn push_image(
        &self,
        auth: &str,
        (name, tag): (&str, &str),
        annotations: Value,
        content: &str,
    ) -> (u16, String) {
        let base = format!("{}/v2/{REPO}/{name}", self.forge.base);
        for blob in ["{}", content] {
            let sent = self
                .forge
                .http
                .post(format!(
                    "{base}/blobs/uploads/?digest={}",
                    digest_of(blob.as_bytes())
                ))
                .header("authorization", auth)
                .body(blob.to_owned())
                .send()
                .await
                .expect("answers");
            assert_eq!(sent.status().as_u16(), 201, "{name}");
        }
        let blob = |media: &str, blob: &str| json!({"mediaType": media, "digest": digest_of(blob.as_bytes()), "size": blob.len()});
        let manifest = json!({
            "schemaVersion": 2,
            "mediaType": "application/vnd.oci.image.manifest.v1+json",
            "config": blob("application/vnd.oci.image.config.v1+json", "{}"),
            "layers": [blob("application/vnd.oci.image.layer.v1.tar", content)],
            "annotations": annotations,
        })
        .to_string();
        let digest = digest_of(manifest.as_bytes());
        let sent = self
            .forge
            .http
            .put(format!("{base}/manifests/{tag}"))
            .header("authorization", auth)
            .header("content-type", "application/vnd.oci.image.manifest.v1+json")
            .body(manifest)
            .send()
            .await
            .expect("answers");
        (sent.status().as_u16(), digest)
    }

    /// Pushes `image` from a running attempt at `sha`, as its job would: the digest.
    async fn job_pushes(
        &self,
        (attempt, sha): (&CiAttemptView, &str),
        image: &str,
        uses: Option<&str>,
        content: &str,
    ) -> String {
        let request = self
            .runner
            .create_calls()
            .into_iter()
            .find(|request| request.attempt_id == attempt.attempt_id)
            .expect("the attempt started");
        let grant = registry_grant(&attempt.attempt_id, &request.lease_token);
        let auth = base64::engine::general_purpose::STANDARD.encode(format!("tartan:{grant}"));
        let mut annotations = json!({"org.opencontainers.image.revision": sha});
        if let Some(uses) = uses {
            annotations["academy.rawkode.tartan.images"] = json!(uses);
        }
        let name = format!("ci/{}/{image}", attempt.attempt_id);
        let (status, digest) = self
            .push_image(&format!("Basic {auth}"), (&name, sha), annotations, content)
            .await;
        assert_eq!(status, 201);
        digest
    }

    /// Pushes a release's image and its settings: the settings' digest.
    async fn build(&self, attempt: &CiAttemptView, sha: &str) -> String {
        let forge = self
            .job_pushes(
                (attempt, sha),
                "deploy/forge",
                None,
                &format!("forge {sha}"),
            )
            .await;
        self.job_pushes(
            (attempt, sha),
            "deploy/settings",
            Some(&format!("deploy/forge@{forge}")),
            &format!("settings {sha}"),
        )
        .await
    }

    async fn end(&self, attempt: &CiAttemptView, at: (&str, &str, &str), script: FakeScript) {
        assert!(self.runner.complete_attempt(&attempt.attempt_id, script));
        self.until(at, |last| {
            last.attempt_id == attempt.attempt_id && last.completed_at_ms.is_some()
        })
        .await;
    }

    async fn pass(&self, attempt: &CiAttemptView, sha: &str) -> CiAttemptView {
        let at = ("release", MAIN, sha);
        self.end(attempt, at, FakeScript::default()).await;
        self.until(at, |last| last.state == "passed").await
    }

    /// The digest `deploy/<image>:<tag>` points at.
    async fn tagged(&self, image: &str, tag: &str) -> Option<String> {
        let answer = self
            .forge
            .http
            .head(format!(
                "{}/v2/{REPO}/deploy/{image}/manifests/{tag}",
                self.forge.base
            ))
            .bearer_auth(&self.forge.token)
            .send()
            .await
            .expect("answers");
        (answer.status().as_u16() == 200).then(|| {
            let digest = answer.headers()["docker-content-digest"].to_str();
            digest.expect("text").to_owned()
        })
    }

    async fn released(&self) -> Option<String> {
        self.tagged("settings", "release").await
    }

    /// Each move of the tag: from, to and the run.
    async fn moves(&self) -> Vec<(Value, Value, Value)> {
        let repo = repo_handle(&self.forge.client, &self.repo_id, None).expect("repo");
        let mut moves = Vec::new();
        let mut after = 0;
        loop {
            let events = repo
                .send(ReadEvents { after, limit: 100 })
                .await
                .expect("events");
            let Some(last) = events.last() else {
                return moves;
            };
            after = last.seq;
            moves.extend(
                events
                    .iter()
                    .filter(|e| {
                        e.kind == "registry.tag.updated"
                            && e.data["name"] == "deploy/settings"
                            && e.data["tag"] == "release"
                    })
                    .map(|e| {
                        let of = |field: &str| e.data[field].clone();
                        (of("previous"), of("digest"), of("run_id"))
                    }),
            );
        }
    }

    async fn run_again(&self, attempt: &CiAttemptView) {
        ci_ledger_handle(&self.forge.client, &self.repo_id, None)
            .expect("ledger")
            .send(RerunCiRun {
                run_id: attempt.run_id.clone(),
                requested_by: "acct_someone".to_owned(),
            })
            .await
            .expect("runs again");
    }
}

async fn world() -> World {
    let runner = Arc::new(FakeRunnerBackend::new());
    runner.set_default_script(FakeScript::Hanging);
    let forge = Forge::start_with_runner("release-tags", runner.clone()).await;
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
    let world = World {
        repo_id: repo["id"].as_str().expect("id").to_owned(),
        runner,
        forge,
    };
    // Nothing starts before the rules are there.
    world.push("package tartan\n").await;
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
    world
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs TARTAN_ENVIRONMENTS_PACKAGE, the module source and a Rivet engine; run scripts/e2e.sh"]
async fn a_release_tag_follows_what_passed_on_main() {
    let world = world().await;
    let sha_of = |attempt: &CiAttemptView| {
        let calls = world.runner.create_calls();
        let request = calls.iter().find(|r| r.attempt_id == attempt.attempt_id);
        request.expect("started").head_sha.clone()
    };
    let owner = format!("Bearer {}", world.forge.token);

    // A release passes: its images are there under its commit, and the tag points at the settings.
    let first = world.release().await;
    let first_sha = sha_of(&first);
    let first_settings = world.build(&first, &first_sha).await;
    assert_eq!(world.released().await, None, "nothing moves while it runs");
    let passed = world.pass(&first, &first_sha).await;
    assert_eq!(world.released().await.as_ref(), Some(&first_settings));
    assert!(world.tagged("forge", &first_sha).await.is_some());
    assert!(!passed.summary.unwrap_or_default().contains("did not move"));
    assert_eq!(
        world.moves().await,
        [(Value::Null, json!(first_settings), json!(first.run_id))]
    );

    // From then on only CI tags that image, whoever asks. Other images are as before.
    for tag in ["release", "latest", &"a".repeat(40)] {
        let (status, _) = world
            .push_image(&owner, ("deploy/settings", tag), json!({}), "planted")
            .await;
        assert_eq!(status, 403, "{tag}");
        let (status, _) = world
            .push_image(&owner, ("deploy/forge", tag), json!({}), "by hand")
            .await;
        assert_eq!(status, 201, "{tag}");
    }
    assert_eq!(world.released().await.as_ref(), Some(&first_settings));

    // Another pipeline in the environment publishes under its commit and moves nothing.
    let other_at = ("other", MAIN, first_sha.as_str());
    let other = world.until(other_at, |a| a.state == "running").await;
    let twin = world
        .job_pushes((&other, &first_sha), "deploy/settings", Some(""), "other")
        .await;
    world.end(&other, other_at, FakeScript::default()).await;
    assert_eq!(world.tagged("settings", &first_sha).await, Some(twin));
    assert_eq!(world.released().await.as_ref(), Some(&first_settings));

    // Neither does a branch that the environment lets in, whatever its own tartan.cue says.
    world
        .forge
        .push_ref(REPO, TOPIC, &"0".repeat(40), &first_sha)
        .await;
    let topic_at = ("release", TOPIC, first_sha.as_str());
    let topic = world.until(topic_at, |a| a.state == "running").await;
    world.build(&topic, &first_sha).await;
    world.end(&topic, topic_at, FakeScript::default()).await;
    assert_eq!(world.moves().await.len(), 1);

    // A run that fails, or finds nothing to do, leaves the tag.
    for script in [
        FakeScript::TaskFailure {
            exit_code: 1,
            report_bytes: None,
        },
        FakeScript::PassedNoWork,
    ] {
        let attempt = world.release().await;
        let sha = sha_of(&attempt);
        world.build(&attempt, &sha).await;
        world.end(&attempt, ("release", MAIN, &sha), script).await;
        assert_eq!(world.released().await.as_ref(), Some(&first_settings));
    }

    // Nor does one that is incomplete, and it says what is wrong.
    let absent = format!("deploy/runner@sha256:{}", "b".repeat(64));
    for (uses, why) in [
        (
            Some(absent.as_str()),
            "does not hold acme/mono/deploy/runner@",
        ),
        (None, "has no annotation academy.rawkode.tartan.images"),
        (Some("deploy/forge:latest"), "must list images as"),
    ] {
        let attempt = world.release().await;
        let sha = sha_of(&attempt);
        world
            .job_pushes((&attempt, &sha), "deploy/settings", uses, &sha)
            .await;
        let passed = world.pass(&attempt, &sha).await;
        let summary = passed.summary.unwrap_or_default();
        assert!(summary.contains(why), "{summary}");
        assert_eq!(world.released().await.as_ref(), Some(&first_settings));
    }
    let attempt = world.release().await;
    let passed = world.pass(&attempt, &sha_of(&attempt)).await;
    let summary = passed.summary.unwrap_or_default();
    assert!(summary.contains("pushed no such image"), "{summary}");

    // An image that an earlier release published counts as there. And another push to main while a
    // release runs doesn't stop it: the newer one starts once it has ended.
    let forge = world.tagged("forge", &first_sha).await.expect("published");
    let second = world.release().await;
    let second_sha = sha_of(&second);
    let uses = format!("deploy/forge@{forge}");
    let second_settings = world
        .job_pushes(
            (&second, &second_sha),
            "deploy/settings",
            Some(&uses),
            "second",
        )
        .await;
    let third_sha = world.push(RULES).await;
    world
        .until(("release", MAIN, &third_sha), |a| {
            a.state == "queued"
                && a.summary
                    .as_deref()
                    .is_some_and(|s| s.contains("waits for"))
        })
        .await;
    world.pass(&second, &second_sha).await;
    assert_eq!(world.released().await.as_ref(), Some(&second_settings));
    assert_eq!(
        world.tagged("settings", &second_sha).await.as_ref(),
        Some(&second_settings)
    );

    // Storing a release fails, and a later one passes first: the late one is stored and the tag
    // stays.
    let third = world.running(&third_sha).await;
    let third_settings = world.build(&third, &third_sha).await;
    let blob = object_store::path::Path::from(format!(
        "registry/blobs/sha256/{}",
        &third_settings["sha256:".len()..]
    ));
    let kept = world.forge.proofs.get(&blob).await.expect("the manifest");
    let kept = kept.bytes().await.expect("its bytes");
    world.forge.proofs.delete(&blob).await.expect("goes away");
    let passed = world.pass(&third, &third_sha).await;
    let summary = passed.summary.unwrap_or_default();
    assert!(summary.contains("has not moved yet"), "{summary}");
    let fourth = world.release().await;
    let fourth_sha = sha_of(&fourth);
    let fourth_settings = world.build(&fourth, &fourth_sha).await;
    world.pass(&fourth, &fourth_sha).await;
    assert_eq!(world.released().await.as_ref(), Some(&fourth_settings));
    world
        .forge
        .proofs
        .put(&blob, kept.into())
        .await
        .expect("comes back");
    world
        .until(("release", MAIN, &third_sha), |a| {
            a.summary
                .as_deref()
                .is_some_and(|s| s.contains("a later release has it"))
        })
        .await;
    assert_eq!(
        world.tagged("settings", &third_sha).await,
        Some(third_settings)
    );
    assert_eq!(world.released().await.as_ref(), Some(&fourth_settings));

    // Running an earlier release again waits for the one that runs, and then goes back.
    let fifth = world.release().await;
    let fifth_sha = sha_of(&fifth);
    let fifth_settings = world.build(&fifth, &fifth_sha).await;
    world.run_again(&second).await;
    let second_at = ("release", MAIN, second_sha.as_str());
    world
        .until(second_at, |a| {
            a.state == "queued"
                && a.summary
                    .as_deref()
                    .is_some_and(|s| s.contains("waits for"))
        })
        .await;
    world.pass(&fifth, &fifth_sha).await;
    assert_eq!(world.released().await.as_ref(), Some(&fifth_settings));
    let back = world.running(&second_sha).await;
    assert_eq!(back.attempt_number, 2);
    world
        .job_pushes(
            (&back, &second_sha),
            "deploy/settings",
            Some(&uses),
            "second",
        )
        .await;
    world.pass(&back, &second_sha).await;
    assert_eq!(world.released().await.as_ref(), Some(&second_settings));
    let moves = world.moves().await;
    assert_eq!(
        moves.last(),
        Some(&(
            json!(fifth_settings),
            json!(second_settings),
            json!(second.run_id)
        ))
    );

    // Repeating it with the same images changes nothing.
    world.run_again(&second).await;
    let same = world
        .until(second_at, |a| a.attempt_number == 3 && a.state == "running")
        .await;
    world
        .job_pushes(
            (&same, &second_sha),
            "deploy/settings",
            Some(&uses),
            "second",
        )
        .await;
    world.pass(&same, &second_sha).await;
    assert_eq!(world.moves().await, moves);
    world.forge.stop().await;
}
