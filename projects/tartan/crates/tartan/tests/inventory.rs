//! Reconcile through real actor calls, the signed webhook and the owner gateway.
//! The Git host is the in-memory test double from `common`.

mod common;

use common::{Forge, PLAIN_MODULE, commit_bytes, commit_time};
use serde_json::{Value, json};
use tartan_forge::{LegacySeed, ReadEvents, RootGroup, forge_handle, group_handle, repo_handle};

const API: &str = "/-/api/inventory";
const PREVIEW: &str = "/-/api/inventory/preview";

async fn apply(forge: &Forge, repo: &str, inventory: Value, expected: &str) -> Value {
    let seq = forge.next_seq();
    let previous = forge.head(repo);
    let parents: Vec<_> = previous.iter().map(String::as_str).collect();
    let commit = forge.git.insert(
        repo,
        "commit",
        commit_bytes(&parents, repo, commit_time(seq)),
    );
    forge.git.set_files(
        repo,
        &commit,
        [
            ("cue.mod/module.cue".into(), PLAIN_MODULE.into()),
            (
                "tartan.cue".into(),
                format!("package tartan\ninventory: {inventory}\n"),
            ),
        ]
        .into(),
    );
    forge
        .git
        .mains
        .lock()
        .expect("mains")
        .insert(repo.into(), commit.clone());
    forge
        .push_ref(
            repo,
            "refs/heads/main",
            previous.as_deref().unwrap_or(&"0".repeat(40)),
            &commit,
        )
        .await;
    let nodes = forge.get(API).await.1;
    let id = nodes["nodes"][repo]["id"]
        .as_str()
        .expect("owner export includes repository id");
    let actor = repo_handle(&forge.client, id, None).expect("repository");
    forge
        .until(
            "configuration event",
            async || {
                let events = actor
                    .send(ReadEvents {
                        after: 0,
                        limit: 500,
                    })
                    .await
                    .expect("events");
                json!(
                    events
                        .into_iter()
                        .find(|e| e.kind == expected && e.data["sha"] == commit)
                )
            },
            |value| !value.is_null(),
        )
        .await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn main_of_one_repository_controls_additive_inventory() {
    // A deployment selects an ID after its owner bootstraps a repository.
    // Seed the pending row with that ID and let Group finish creation normally.
    let id = format!("inventory-{}", std::process::id());
    let forge = Forge::start_with_inventory("inventory", &id).await;
    let admin = forge_handle(&forge.client).expect("forge");
    let root = admin.send(RootGroup {}).await.expect("root");
    group_handle(&forge.client, &root.id, None).expect("group").send(LegacySeed {
        statements: vec![format!("INSERT INTO children(slug,kind,id,git_location) VALUES ('control','repo','{id}','tartan/{id}')")],
    }).await.expect("bootstrap row");
    for slug in ["control", "ordinary"] {
        forge
            .ok("/-/api/tree", json!({"kind":"repo","slug":slug}))
            .await;
    }
    let response = forge
        .http
        .get(format!("{}{API}", forge.base))
        .send()
        .await
        .expect("GET");
    assert!(!response.status().is_success());
    let desired = json!({
        "groups":["work/nested","work"],
        "repositories":["work/nested/api"],
        "placements":{"group/work":forge.pool()},
        "subscribers":{"report":"repo.>"}
    });
    let preview = forge.ok(PREVIEW, desired.clone()).await;
    assert_eq!(preview["create"]["work/nested/api"], "repo");
    assert!(forge.get(API).await.1["nodes"]["work"].is_null());

    let refused = apply(&forge, "ordinary", desired.clone(), "config.refused").await;
    assert!(
        refused.to_string().contains("inventory_repository"),
        "{refused}"
    );
    assert!(forge.get(API).await.1["nodes"]["work"].is_null());
    let conflict =
        json!({"groups":["ordinary","must-never-exist"], "subscribers":{"bad":"bad..pattern"}});
    assert_eq!(forge.post(PREVIEW, conflict.clone()).await.0, 400);
    apply(&forge, "control", conflict, "config.refused").await;
    assert!(forge.get(API).await.1["nodes"]["must-never-exist"].is_null());

    apply(&forge, "control", desired.clone(), "config.applied").await;
    let first = forge.get(API).await.1;
    assert_eq!(
        first["nodes"]["work/nested/api"]["pool"],
        forge.pool(),
        "{first}"
    );
    assert_eq!(first["inventory"]["subscribers"]["report"], "repo.>");
    assert_eq!(first["inventory"]["placements"], desired["placements"]);
    let plan = forge.ok(PREVIEW, first["inventory"].clone()).await;
    assert_eq!(plan["create"], json!({}));
    assert_eq!(plan["placements"], json!({}));
    assert_eq!(plan["subscribers"], json!([]));

    apply(&forge, "control", desired, "config.applied").await;
    assert_eq!(forge.get(API).await.1, first);
    let events = admin
        .send(ReadEvents {
            after: 0,
            limit: 500,
        })
        .await
        .expect("forge events");
    for kind in ["placement.set", "subscriber.registered"] {
        assert_eq!(events.iter().filter(|e| e.kind == kind).count(), 1);
    }
    apply(&forge, "control", json!({}), "config.applied").await;
    assert_eq!(forge.get(API).await.1, first, "omission never deletes");
    let release = json!({"reset_placements":["group/work"],"stop_subscribers":["report"]});
    let preview = forge.ok(PREVIEW, release.clone()).await;
    assert_eq!(
        preview["fixed_pools"]["work/nested/api"]["running"],
        forge.pool()
    );
    apply(&forge, "control", release, "config.applied").await;
    let last = forge.get(API).await.1;
    assert_eq!(last["nodes"], first["nodes"]);
    assert_eq!(last["inventory"]["placements"], json!({}));
    assert_eq!(last["inventory"]["subscribers"], json!({}));
    assert!(forge.git.deleted.lock().expect("host").is_empty());
    forge.stop().await;
}
