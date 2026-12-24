//! What a repository's extensions and its people see after it moved: open issues count where it is
//! now, also after it moved back, extensions learn its address, and notifications lead to it.
//!
//! Needs `RIVET_ENGINE_BINARY_PATH`, `TARTAN_ISSUES_PACKAGE`, `TARTAN_MODULE_SOURCE`,
//! `CUE_REGISTRY` and `CUE_BIN` (see `scripts/e2e.sh`).

mod common;

use std::collections::BTreeMap;

use common::{Forge, PLAIN_MODULE};
use serde_json::{Value, json};
use tartan_forge::{MoveQuery, MoveState, StartMove, forge_handle};

const ISSUES: &str = "issues.tartan.rawkode.academy";
const CONFIG: &str = r#"package tartan
extensions: "issues.tartan.rawkode.academy": version: "0.13.0"
"#;

async fn moves(forge: &Forge, from: &str, to: &str) {
    let actor = forge_handle(&forge.client).expect("a handle");
    let started = actor
        .send(StartMove {
            from: from.parse().expect("a path"),
            to: to.parse().expect("a path"),
            by: "somebody".to_owned(),
        })
        .await
        .expect("answers")
        .expect("it starts");
    let read = async || {
        let id = Some(started.id.clone());
        let found = actor.send(MoveQuery { id }).await.expect("answers");
        json!(found.expect("it is recorded"))
    };
    forge
        .until("the move is done", read, |m| {
            m["state"] == json!(MoveState::Done)
        })
        .await;
}

/// Waits until each node has as many open issues, the top level by the name "".
async fn counts(forge: &Forge, expected: &[(&str, u64)]) {
    let read = async || {
        let mut seen = BTreeMap::new();
        for (path, _) in expected {
            let at = format!("/-/api/tree/{path}");
            let (_, node) = forge.get(at.trim_end_matches('/')).await;
            seen.insert(*path, node["open_issues"].clone());
        }
        json!(seen)
    };
    forge
        .until("the counts follow", read, |seen| {
            expected.iter().all(|(path, open)| seen[*path] == *open)
        })
        .await;
}

async fn create_issue(forge: &Forge, path: &str, title: &str) {
    let at = format!("/-/api/tree/{path}/-/extensions/{ISSUES}/tools/create");
    forge.ok(&at, json!({"title": title})).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs the first-party modules, the module registries and a Rivet engine; run scripts/e2e.sh"]
async fn issues_and_notifications_follow_a_repository() {
    let forge = Forge::start("moves-issues-test").await;
    forge.sync_extension_modules().await;
    let (status, _) = forge
        .put("/-/api/subscribers/audit", json!({"pattern": ">"}))
        .await;
    assert_eq!(status, 204);
    for (parent, kind, slug) in [
        ("", "group", "acme"),
        ("", "group", "globex"),
        ("/acme", "group", "web"),
        ("/acme/web", "repo", "site"),
    ] {
        let at = format!("/-/api/tree{parent}");
        forge.ok(&at, json!({"kind": kind, "slug": slug})).await;
    }

    // The owner pushes the configuration, and is told when it applies.
    let owner = common::account(&forge.base, &forge.identity.devnet, &forge.identity.owner).await;
    let path = "acme/web/site";
    let seq = forge.next_seq();
    let commit = common::commit_bytes(&[], "configure", common::commit_time(seq));
    let sha = forge.git.insert(path, "commit", commit);
    let files = [("cue.mod/module.cue", PLAIN_MODULE), ("tartan.cue", CONFIG)];
    let files = files.map(|(name, text)| (name.to_owned(), text.to_owned()));
    forge.git.set_files(path, &sha, BTreeMap::from(files));
    let zero = "0".repeat(40);
    let mut push = common::ref_event(path, seq, "refs/heads/main", &zero, &sha);
    push["pusher"] = json!(owner);
    assert_eq!(forge.hook(&json!([push])).await, 204);
    forge
        .until_installed(path, &["issues.tartan.rawkode.academy@0.13.0"])
        .await;
    let session = common::cli_session(&forge, &forge.identity.owner).await;
    let inbox = async || {
        let answer = forge
            .http
            .get(format!("{}/-/api/notifications", forge.base))
            .bearer_auth(&session)
            .send()
            .await
            .expect("answers");
        answer.json::<Value>().await.expect("JSON")
    };
    let filed_at = |path: &'static str| {
        move |page: &Value| {
            page["notifications"].as_array().is_some_and(|filed| {
                !filed.is_empty() && filed.iter().all(|n| n["repo_path"] == path)
            })
        }
    };
    forge
        .until("it is notified", inbox, filed_at("acme/web/site"))
        .await;

    create_issue(&forge, path, "One").await;
    create_issue(&forge, path, "Two").await;
    counts(&forge, &[(path, 2), ("acme/web", 2), ("acme", 2), ("", 2)]).await;

    // Into another group: it counts there and no longer here.
    moves(&forge, path, "globex/site").await;
    let moved = [
        ("globex/site", 2),
        ("globex", 2),
        ("acme/web", 0),
        ("acme", 0),
        ("", 2),
    ];
    counts(&forge, &moved).await;
    forge
        .until("notifications lead there", inbox, filed_at("globex/site"))
        .await;
    create_issue(&forge, "globex/site", "Three").await;
    counts(&forge, &[("globex", 3), ("acme", 0), ("", 3)]).await;
    let told = async || {
        let mut events = forge.received("audit").await;
        events.retain(|e| e["type"] == format!("x.{ISSUES}.issue.created"));
        Value::from(events)
    };
    let events = forge
        .until("it is told", told, |e| {
            e.as_array().is_some_and(|e| e.len() == 3)
        })
        .await;
    assert_eq!(events[0]["data"]["path"], "acme/web/site", "{events}");
    assert_eq!(events[2]["data"]["path"], "globex/site", "{events}");

    // Back again it counts as before, also with what changed meanwhile.
    moves(&forge, "globex/site", path).await;
    counts(
        &forge,
        &[("globex", 0), ("acme/web", 3), ("acme", 3), ("", 3)],
    )
    .await;
    create_issue(&forge, path, "Four").await;
    counts(&forge, &[("globex", 0), ("acme", 4), ("", 4)]).await;

    // A group takes its count with it, also when a repository goes back into it.
    moves(&forge, "acme/web", "globex/web").await;
    counts(&forge, &[("globex/web", 4), ("globex", 4), ("acme", 0)]).await;
    moves(&forge, "globex/web/site", "acme/site").await;
    counts(&forge, &[("globex/web", 0), ("globex", 0), ("acme", 4)]).await;
    moves(&forge, "globex/web", "acme/web").await;
    moves(&forge, "acme/site", path).await;
    counts(&forge, &[("acme/web", 4), ("acme", 4), ("globex", 0)]).await;
    create_issue(&forge, path, "Five").await;
    counts(&forge, &[("acme/web", 5), ("acme", 5), ("", 5)]).await;
    forge.stop().await;
}
