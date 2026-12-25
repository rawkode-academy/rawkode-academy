//! Repository images: a repository's comes from its applied `tartan.cue` and is shown wherever
//! the repository is listed. Images are configuration, never set through the API.
//!
//! Needs a Rivet engine binary: set `RIVET_ENGINE_BINARY_PATH` (see `scripts/e2e.sh`).

mod common;

use common::Forge;
use serde_json::{Value, json};

const REPO_IMAGE: &str = "assets/web.svg";

/// The listed child of `listing` at `path`.
fn child<'a>(listing: &'a Value, path: &str) -> &'a Value {
    listing["children"]
        .as_array()
        .expect("children")
        .iter()
        .find(|child| child["path"] == path)
        .unwrap_or_else(|| panic!("{path} in {listing}"))
}

async fn patch(forge: &Forge, path: &str, body: Value) -> (u16, Value) {
    forge.send(reqwest::Method::PATCH, path, Some(body)).await
}

/// Pushes `config` to `acme/web`, waits until the forge applies it, and answers its commit.
async fn apply(forge: &Forge, config: &str) -> String {
    let commit = forge.push_config("acme/web", Some(config)).await;
    forge
        .until(
            "configuration applied",
            async || forge.get("/-/api/tree/acme/web/-/config/status").await.1,
            |status| status["applied"]["commit"] == commit,
        )
        .await;
    commit
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn repositories_show_their_configured_images() {
    let forge = Forge::start("images").await;
    for (path, body) in [
        ("/-/api/tree", json!({"kind": "group", "slug": "acme"})),
        ("/-/api/tree/acme", json!({"kind": "repo", "slug": "web"})),
    ] {
        forge.ok(path, body).await;
    }

    // Nothing is configured: no image anywhere.
    let (_, group) = forge.get("/-/api/tree/acme").await;
    assert!(group.get("image").is_none(), "{group}");
    assert!(child(&group, "acme/web").get("image").is_none(), "{group}");

    // A repository's image is its applied configuration's.
    // The versioned URL bypasses cached metadata and pins the image to the applied commit.
    let commit = apply(&forge, &format!("package tartan\nimage: {REPO_IMAGE:?}\n")).await;
    let url = format!("/-/api/tree/acme/web/-/code/blob/{commit}/{REPO_IMAGE}?raw&v=2");
    let (status, repo) = forge.get("/-/api/tree/acme/web").await;
    assert_eq!((status, repo["image"].clone()), (200, json!(url)));
    let (_, group) = forge.get("/-/api/tree/acme").await;
    assert_eq!(child(&group, "acme/web")["image"], json!(url), "{group}");

    // It cannot be set through the API: the configuration is the source of truth.
    let (status, body) = patch(&forge, "/-/api/tree/acme/web", json!({"image": REPO_IMAGE})).await;
    assert_eq!(status, 405, "{body}");
    let (status, body) = patch(&forge, "/-/api/tree/acme", json!({"image": REPO_IMAGE})).await;
    assert_eq!(status, 405, "{body}");

    // Removing it from the configuration removes it everywhere.
    apply(&forge, "package tartan\n").await;
    let (_, repo) = forge.get("/-/api/tree/acme/web").await;
    assert!(repo.get("image").is_none(), "{repo}");
    let (_, group) = forge.get("/-/api/tree/acme").await;
    assert!(child(&group, "acme/web").get("image").is_none(), "{group}");

    forge.stop().await;
}
