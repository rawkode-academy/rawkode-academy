//! `ci.allowed_repos` admits repositories by id, whatever their address.
//!
//! Needs a Rivet engine binary: set `RIVET_ENGINE_BINARY_PATH` (see `scripts/e2e.sh`).

mod common;

use std::sync::Arc;

use serde_json::json;
use tartan_forge::ci::FakeRunnerBackend;

#[tokio::test(flavor = "multi_thread")]
async fn a_repository_that_is_not_listed_runs_no_ci() {
    let forge = common::Forge::start_with_runner_for(
        "ci-allowed-test",
        Arc::new(FakeRunnerBackend::new()),
        vec!["01m9rnqh7xpjn7v7rm8d6a8tsp".to_owned()],
    )
    .await;
    forge
        .ok("/-/api/tree", json!({"kind": "repo", "slug": "blocked"}))
        .await;
    let (status, reply) = forge
        .post(
            "/-/api/tree/blocked/-/ci/dispatch",
            json!({
                "project": "web",
                "pipeline": "ci",
                "ref_name": "refs/heads/main",
                "head_sha": "a".repeat(40),
                "no_base_reason": "manual",
            }),
        )
        .await;
    assert_eq!(status, 403, "{reply}");
    forge.stop().await;
}
