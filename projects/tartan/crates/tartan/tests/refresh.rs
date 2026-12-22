//! Refreshing a repository: the forge reads `main` from the Git host again and applies its
//! configuration, for a push it never heard of or a configuration to apply again.
//!
//! Needs a Rivet engine binary: set `RIVET_ENGINE_BINARY_PATH` (see `scripts/e2e.sh`).

mod common;

use std::collections::BTreeMap;

use common::{Forge, PLAIN_MODULE};
use serde_json::{Value, json};
use tartan_forge::{ReadEvents, RefreshMain, RefreshOutcome, repo_handle};

const REPO: &str = "acme/web";

fn image(path: &str) -> String {
    format!("package tartan\nimage: {path:?}\n")
}

async fn applied(forge: &Forge, commit: &str) -> Value {
    forge
        .until(
            "configuration applied",
            async || forge.get("/-/api/tree/acme/web/-/config/status").await.1,
            |status| status["applied"]["commit"] == commit && status["pending"].is_null(),
        )
        .await
}

/// Moves `main` on the Git host to a commit holding `config`, without telling the forge.
fn move_main(forge: &Forge, commit: &str, config: &str) {
    forge.git.set_files(
        REPO,
        commit,
        BTreeMap::from([
            ("cue.mod/module.cue".to_owned(), PLAIN_MODULE.to_owned()),
            ("tartan.cue".to_owned(), config.to_owned()),
        ]),
    );
    host_main(forge, commit);
}

fn host_main(forge: &Forge, commit: &str) {
    forge
        .git
        .mains
        .lock()
        .expect("never poisoned")
        .insert(REPO.to_owned(), commit.to_owned());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_refresh_applies_main_again_and_finds_a_missed_push() {
    let forge = Forge::start("refresh").await;
    for (path, body) in [
        ("/-/api/tree", json!({"kind": "group", "slug": "acme"})),
        ("/-/api/tree/acme", json!({"kind": "repo", "slug": "web"})),
    ] {
        forge.ok(path, body).await;
    }
    let (_, node) = forge.get("/-/api/tree/acme/web").await;
    let id = node["id"].as_str().expect("an id");
    let repo = repo_handle(&forge.client, id, None).expect("a handle");
    let refresh = async || repo.send(RefreshMain {}).await.expect("refreshes");
    let times_applied = async |commit: &str| {
        let events = repo
            .send(ReadEvents {
                after: 0,
                limit: 500,
            })
            .await
            .expect("events");
        events
            .iter()
            .filter(|event| event.kind == "config.applied" && event.data["sha"] == commit)
            .count()
    };

    // Nothing was pushed yet.
    assert_eq!(refresh().await, RefreshOutcome::NoMain);

    // The configuration already applied is applied again.
    let first = forge.push_config(REPO, Some(&image("a.svg"))).await;
    host_main(&forge, &first);
    applied(&forge, &first).await;
    assert_eq!(times_applied(&first).await, 1);
    assert_eq!(
        refresh().await,
        RefreshOutcome::Applying {
            commit: first.clone(),
            known: Some(first.clone()),
        }
    );
    forge
        .until(
            "applied twice",
            async || json!(times_applied(&first).await),
            |times| *times == 2,
        )
        .await;

    // A push the forge never heard of is found.
    let missed = "b".repeat(40);
    move_main(&forge, &missed, &image("b.svg"));
    assert_eq!(
        refresh().await,
        RefreshOutcome::Applying {
            commit: missed.clone(),
            known: Some(first),
        }
    );
    applied(&forge, &missed).await;
    let (_, node) = forge.get("/-/api/tree/acme/web").await;
    assert!(
        node["image"]
            .as_str()
            .is_some_and(|url| url.contains("b.svg")),
        "{node}"
    );

    // Under a signing rule only a push is checked, so an unheard commit is not applied. The one
    // the forge knows still is.
    let signed = "c".repeat(40);
    let rule = "signing: require: [{refs: [\"refs/heads/release\"], signers: [\"did:plc:ewvi7nxzyoun6zhxrhs64oiz\"]}]\n";
    move_main(&forge, &signed, &format!("package tartan\n{rule}"));
    refresh().await;
    applied(&forge, &signed).await;
    let unheard = "d".repeat(40);
    move_main(&forge, &unheard, &image("d.svg"));
    assert_eq!(
        refresh().await,
        RefreshOutcome::Unchecked { commit: unheard }
    );
    applied(&forge, &signed).await;
    host_main(&forge, &signed);
    assert!(matches!(refresh().await, RefreshOutcome::Applying { .. }));
}
