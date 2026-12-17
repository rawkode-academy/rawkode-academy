//! Group and repository images: a repository's comes from its applied `tartan.cue`, a group's
//! is set by an owner through the tree API, and both are shown wherever the node is listed.
//!
//! Needs a Rivet engine binary: set `RIVET_ENGINE_BINARY_PATH` (see `scripts/e2e.sh`).

mod common;

use common::Forge;
use serde_json::{Value, json};

const GROUP_IMAGE: &str = "https://example.com/acme.svg";
const REPO_IMAGE: &str = "https://example.com/web.svg";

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

/// Pushes `config` to `acme/web` and waits until the forge applies it.
async fn apply(forge: &Forge, config: &str) {
    let commit = forge.push_config("acme/web", Some(config)).await;
    forge
        .until(
            "configuration applied",
            async || forge.get("/-/api/tree/acme/web/-/config/status").await.1,
            |status| status["applied"]["commit"] == commit,
        )
        .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn groups_and_repositories_show_their_configured_images() {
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
    apply(&forge, &format!("package tartan\nimage: {REPO_IMAGE:?}\n")).await;
    let (status, repo) = forge.get("/-/api/tree/acme/web").await;
    assert_eq!((status, repo["image"].clone()), (200, json!(REPO_IMAGE)));
    let (_, group) = forge.get("/-/api/tree/acme").await;
    assert_eq!(child(&group, "acme/web")["image"], REPO_IMAGE, "{group}");

    // It cannot be set through the API: the configuration is the source of truth.
    let (status, body) = patch(
        &forge,
        "/-/api/tree/acme/web",
        json!({"image": GROUP_IMAGE}),
    )
    .await;
    assert_eq!(status, 400, "{body}");

    // Removing it from the configuration removes it everywhere.
    apply(&forge, "package tartan\n").await;
    let (_, repo) = forge.get("/-/api/tree/acme/web").await;
    assert!(repo.get("image").is_none(), "{repo}");
    let (_, group) = forge.get("/-/api/tree/acme").await;
    assert!(child(&group, "acme/web").get("image").is_none(), "{group}");

    // A group's image is set by an owner, and only to an absolute http(s) URL.
    for bad in [
        json!({"image": "/acme.svg"}),
        json!({"image": "javascript:alert(1)"}),
        json!({"image": 42}),
    ] {
        let (status, body) = patch(&forge, "/-/api/tree/acme", bad.clone()).await;
        assert_eq!(status, 400, "{bad}: {body}");
    }
    let (status, group) = patch(&forge, "/-/api/tree/acme", json!({"image": GROUP_IMAGE})).await;
    assert_eq!(
        (status, group["image"].clone()),
        (200, json!(GROUP_IMAGE)),
        "{group}"
    );
    let (_, group) = forge.get("/-/api/tree/acme").await;
    assert_eq!(group["image"], GROUP_IMAGE, "{group}");
    let (_, top) = forge.get("/-/api/tree").await;
    assert_eq!(child(&top, "acme")["image"], GROUP_IMAGE, "{top}");

    // `null` clears it.
    let (status, body) = patch(&forge, "/-/api/tree/acme", json!({"image": null})).await;
    assert_eq!(status, 200, "{body}");
    let (_, group) = forge.get("/-/api/tree/acme").await;
    assert!(group.get("image").is_none(), "{group}");
    let (_, top) = forge.get("/-/api/tree").await;
    assert!(child(&top, "acme").get("image").is_none(), "{top}");

    forge.stop().await;
}
