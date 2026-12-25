//! Monorepo projects (spec monorepo-projects): a repository whose module holds cuenv projects
//! (`package cuenv` with a `name`) gets each one as a first-class place with its own
//! installations, configured by the root's `projects` defaults unified with the project's own
//! `package tartan`. A project's Kanban hears only its own project's Issues, issues move between
//! the repository's and its projects' Issues, and a project removed from the module loses its
//! installations.
//!
//! Needs `RIVET_ENGINE_BINARY_PATH`, `TARTAN_EXTENSION_MODULES`, `TARTAN_MODULE_SOURCE`,
//! `CUE_REGISTRY` and `CUE_BIN` (see `scripts/e2e.sh`).

mod common;

use common::{Forge, repository_module};
use serde_json::{Value, json};

const ISSUES_ID: &str = "issues.tartan.rawkode.academy";
const KANBAN_ID: &str = "kanban.tartan.rawkode.academy";

/// The root configuration: Issues for the repository itself, and Issues by default for every
/// project.
const ROOT: &str = r#"package tartan

import (
	"tartan.rawkode.academy/types"
	"tartan.rawkode.academy/issues"
)

extensions: "issues.tartan.rawkode.academy": issues.#Extension & {
    settings: closeFromCommits: {repository: true, projects: ["site"]}
}

projects: extensions: "issues.tartan.rawkode.academy": issues.#Extension & {settings: properties: {
	status: types.#Select & {options: ["todo", "done"], default: "todo"}
}}
"#;

/// The `api` project's own configuration: an image, and Kanban too, over its own Issues.
const API: &str = r#"package tartan

import "tartan.rawkode.academy/kanban"

image: "assets/api.svg"

extensions: "kanban.tartan.rawkode.academy": kanban.#Extension & {
	#issues: extensions."issues.tartan.rawkode.academy"
	settings: boards: open: columns: "state"
}
"#;

fn site_config(prefix: &str) -> String {
    format!("package tartan\nextensions: \"{ISSUES_ID}\": settings: prefix: \"{prefix}\"\n")
}

fn files(with_site: bool) -> Vec<(&'static str, String)> {
    let mut files = vec![
        ("cue.mod/module.cue", repository_module()),
        ("tartan.cue", ROOT.to_owned()),
        // The root's cuenv package is a base, not a project: it has no name.
        ("env.cue", "package cuenv\n\nenv: CI: \"true\"\n".to_owned()),
        (
            "services/api/env.cue",
            "package cuenv\n\nname: \"api\"\n".to_owned(),
        ),
        ("services/api/tartan.cue", API.to_owned()),
    ];
    if with_site {
        files.push(("site/tartan.cue", site_config("WEB")));
        files.push((
            "site/env.cue",
            "package cuenv\n\nname: \"site\"\n".to_owned(),
        ));
    }
    files
}

async fn push(forge: &Forge, with_site: bool) {
    let files = files(with_site);
    let files: Vec<(&str, &str)> = files.iter().map(|(p, c)| (*p, c.as_str())).collect();
    forge.push_files("acme/mono", &files).await;
}

const REPO: &str = "/-/api/tree/acme/mono/-";

/// A scope's resource: the repository's (`""`) or a project's.
fn scoped(project: &str, rest: &str) -> String {
    match project {
        "" => format!("{REPO}/{rest}"),
        name => format!("{REPO}/projects/{name}/{rest}"),
    }
}

fn tool(project: &str, extension: &str, tool: &str) -> String {
    scoped(project, &format!("extensions/{extension}/tools/{tool}"))
}

fn names(list: &Value, key: &str) -> Vec<String> {
    let mut names: Vec<String> = list
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| item[key].as_str().map(str::to_owned))
        .collect();
    names.sort();
    names
}

/// A real webhook and Git range. The pusher, never the authorship field, controls the close.
async fn land(forge: &Forge, old: &str, account: &str, message: &str, count: usize) -> String {
    let seq = forge.next_seq();
    let landed = forge.git.insert(
        "acme/mono",
        "commit",
        common::commit_bytes(&[old], message, common::commit_time(seq)),
    );
    forge.git.set_files(
        "acme/mono",
        &landed,
        files(true)
            .into_iter()
            .map(|(p, v)| (p.to_owned(), v))
            .collect(),
    );
    forge.git.commit_pages.lock().expect("pages").insert(
        ("acme/mono".into(), landed.clone()),
        tartan_forge::CommitPage {
            truncated: false,
            commits: (0..count)
                .map(|i| tartan_forge::ListedCommit {
                    id: if i == 0 {
                        landed.clone()
                    } else {
                        format!("{i:040x}")
                    },
                    change_id: None,
                    author: "Somebody else".into(),
                    time_ms: 1,
                    message: message.into(),
                })
                .collect(),
        },
    );
    forge
        .push_ref_as("acme/mono", "refs/heads/main", old, &landed, account)
        .await;
    landed
}

async fn closing_notice(forge: &Forge, expected: &str) {
    let page = format!("{REPO}/extensions/{ISSUES_ID}/render/issues");
    forge
        .until(
            "issue closing report",
            async || forge.post(&page, json!({"route":""})).await.1,
            |doc| doc.to_string().contains(expected),
        )
        .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs the first-party modules, the module registries and a Rivet engine; run scripts/e2e.sh"]
async fn projects_get_their_own_installations_and_issues_move_between_them() {
    let forge = Forge::start("projects-test").await;
    forge
        .ok("/-/api/tree", json!({"kind": "group", "slug": "acme"}))
        .await;
    forge
        .ok("/-/api/tree/acme", json!({"kind": "repo", "slug": "mono"}))
        .await;
    let report = forge.sync_extension_modules().await;
    assert_eq!(report.registered.len(), 2, "{report:?}");

    push(&forge, true).await;

    // Both named cuenv packages are projects; the unnamed root is not.
    let projects = forge
        .until(
            "two projects",
            async || forge.get(&format!("{REPO}/projects")).await.1,
            |list| names(list, "name") == ["api", "site"],
        )
        .await;
    let roots: Vec<(&str, &str)> = projects
        .as_array()
        .expect("a list")
        .iter()
        .map(|p| {
            (
                p["name"].as_str().unwrap_or_default(),
                p["root"].as_str().unwrap_or_default(),
            )
        })
        .collect();
    assert_eq!(roots, vec![("api", "services/api"), ("site", "site")]);

    // A project's own configuration names its image, from the project's directory; a project
    // without one has none.
    let projects = forge
        .until(
            "the api project's image",
            async || forge.get(&format!("{REPO}/projects")).await.1,
            |list| {
                list.as_array().is_some_and(|list| {
                    list.iter().any(|p| {
                        p["name"] == "api"
                            && p["image"].as_str().is_some_and(|url| {
                                url.starts_with("/-/api/tree/acme/mono/-/code/blob/")
                                    && url.ends_with("/services/api/assets/api.svg?raw&v=2")
                            })
                    })
                })
            },
        )
        .await;
    let site = projects
        .as_array()
        .and_then(|list| list.iter().find(|p| p["name"] == "site"))
        .expect("site");
    assert!(site.get("image").is_none(), "{site}");

    let completed = async |commit: &str| {
        forge
            .until(
                "project index at checked commit",
                async || forge.get(&format!("{REPO}/config/status")).await.1,
                |status| {
                    status["projects"]["commit"] == commit
                        && status["projects"]["state"] != "pending"
                },
            )
            .await["projects"]
            .clone()
    };
    let source = projects[0]["sha"].as_str().expect("source commit");
    let checked = completed(source).await;
    assert_eq!(checked["state"], "ready", "{checked}");
    assert_eq!(checked["count"], 2);
    assert_eq!(checked["mapCommit"], source);
    let (_, page) = forge.get(&format!("{REPO}/events?latest=true&n=20")).await;
    assert!(
        page["events"]
            .as_array()
            .expect("events")
            .iter()
            .any(|event| event["type"] == "projects.indexed"
                && event["data"]["count"] == 2
                && event["data"]["sha"] == source),
        "{page}"
    );

    // A code-only change verifies the map without changing its provenance.
    let same = files(true);
    let mut same: Vec<_> = same.iter().map(|(p, c)| (*p, c.as_str())).collect();
    same.push(("README.md", "A new readme."));
    let next = forge.push_files("acme/mono", &same).await;
    let reused = completed(&next).await;
    assert_eq!(reused["state"], "ready", "{reused}");
    assert_eq!(reused["mapCommit"], source);
    assert_ne!(source, next);

    // The repository has Issues; every project takes Issues from the defaults, and api adds
    // Kanban in its own package.
    let installed = async |project: &str| {
        forge
            .until(
                &format!("the installations of {project:?}"),
                async || forge.get(&scoped(project, "extensions")).await.1,
                |list| !names(list, "extension_id").is_empty(),
            )
            .await
    };
    assert_eq!(names(&installed("").await, "extension_id"), vec![ISSUES_ID]);
    forge
        .until(
            "api's Kanban",
            async || forge.get(&scoped("api", "extensions")).await.1,
            |list| names(list, "extension_id") == [ISSUES_ID, KANBAN_ID],
        )
        .await;
    assert_eq!(
        names(&installed("site").await, "extension_id"),
        vec![ISSUES_ID]
    );
    let (status, _) = forge.get(&format!("{REPO}/projects/nope")).await;
    assert_eq!(status, 404);
    let (status, _) = forge
        .get(&scoped(
            "site",
            &format!("extensions/{KANBAN_ID}/tools/board"),
        ))
        .await;
    assert_eq!(status, 405, "a call is a POST");
    let (status, _) = forge
        .post(&tool("site", KANBAN_ID, "board"), json!({"board": "open"}))
        .await;
    assert_eq!(status, 404, "site has no Kanban");

    // Discovery is installation scoped. A read-only call cannot be tricked into writing
    // by a stale or malicious client, even with this test's owner token.
    let (status, site_tools) = forge.get(&scoped("site", "tools")).await;
    assert_eq!(status, 200, "{site_tools}");
    let tools = site_tools.as_array().expect("tools");
    assert!(tools.iter().all(|t| t["extension"] == ISSUES_ID));
    let list = tools.iter().find(|t| t["name"] == "list").expect("list");
    assert_eq!(list["access"], "read");
    let pin = list["pin"].as_str().expect("pin");
    let path = tool("site", ISSUES_ID, "list");
    let (status, response) = forge
        .post(&format!("{path}?tool_pin={pin}&read_only=true"), json!({}))
        .await;
    assert_eq!(status, 200, "{response}");
    let (status, _) = forge
        .post(&format!("{path}?tool_pin=wrong"), json!({}))
        .await;
    assert_eq!(status, 409);
    let (status, _) = forge
        .post(
            &format!("{}?read_only=true", tool("site", ISSUES_ID, "create")),
            json!({"title":"Must not create"}),
        )
        .await;
    assert_eq!(status, 403);
    let (status, _) = forge
        .get(&scoped("site", &format!("extensions/{KANBAN_ID}/events")))
        .await;
    assert_eq!(status, 404);
    let (status, _) = forge.get(&scoped("nope", "tools")).await;
    assert_eq!(status, 404);

    // Each project's Issues is its own: numbers start again, and the defaults' property applies.
    let api_issue = forge
        .ok(
            &tool("api", ISSUES_ID, "create"),
            json!({"title": "API crash"}),
        )
        .await;
    assert_eq!(api_issue["issue"]["number"], 1, "{api_issue}");
    assert_eq!(
        api_issue["issue"]["properties"]["status"], "todo",
        "{api_issue}"
    );
    let site_issue = forge
        .ok(
            &tool("site", ISSUES_ID, "create"),
            json!({"title": "Site typo"}),
        )
        .await;
    assert_eq!(site_issue["issue"]["number"], 1, "{site_issue}");
    assert_eq!(site_issue["issue"]["key"], "WEB-1");
    assert_eq!(api_issue["issue"]["key"], "#1");
    assert_eq!(
        forge
            .get(&format!("{REPO}/issue-references?keys=WEB-1,WEB-9,API-1"))
            .await,
        (
            200,
            json!({"WEB-1":format!("/acme/mono/-/p/site/x/{ISSUES_ID}/1")})
        )
    );

    forge
        .until(
            "both projects report one open issue without counting repository issues",
            async || forge.get(&format!("{REPO}/projects")).await.1,
            |rows| rows[0]["open_issues"] == 1 && rows[1]["open_issues"] == 1,
        )
        .await;
    let events = |project: &str| scoped(project, &format!("extensions/{ISSUES_ID}/events"));
    let (status, page) = forge.get(&format!("{}?n=1", events("site"))).await;
    assert_eq!(status, 200, "{page}");
    assert!(
        page["events"][0]["type"]
            .as_str()
            .is_some_and(|t| t.ends_with("issue.created")),
        "{page}"
    );
    assert!(page["events"][0].get("data").is_none());
    let resume = format!(
        "?after={}&source={}",
        page["after"],
        page["source"].as_str().expect("source")
    );
    let (status, next) = forge.get(&format!("{}{resume}", events("site"))).await;
    assert_eq!(status, 200);
    assert_eq!(next["events"], json!([]));
    let (status, _) = forge.get(&format!("{}{resume}", events("api"))).await;
    assert_eq!(
        status, 409,
        "a different installation cannot reuse a cursor"
    );
    let (status, repo_events) = forge.get(&format!("{REPO}/events?n=1&latest=true")).await;
    assert_eq!(status, 200);
    assert!(
        repo_events["events"][0].get("data").is_some(),
        "{repo_events}"
    );

    // api's Kanban hears api's Issues only.
    let board = forge
        .until(
            "api's board",
            async || {
                forge
                    .ok(&tool("api", KANBAN_ID, "board"), json!({"board": "open"}))
                    .await
            },
            |view| view.to_string().contains("API crash"),
        )
        .await;
    assert!(!board.to_string().contains("Site typo"), "{board}");

    // An issue filed against the repository moves to site: site gets it as its next number,
    // and the original is closed with a link.
    let filed = forge
        .ok(
            &tool("", ISSUES_ID, "create"),
            json!({"title": "Wrongly filed", "body": "Belongs to the site."}),
        )
        .await;
    let number = filed["issue"]["number"].as_u64().expect("a number");
    let comment = forge
        .ok(
            &tool("", ISSUES_ID, "comment"),
            json!({"number": number, "body": "Still happening."}),
        )
        .await;
    let moved = forge
        .ok(
            &format!("{REPO}/issues/{number}/move"),
            json!({"to": "site"}),
        )
        .await;
    assert_eq!(moved["to"]["project"], "site", "{moved}");
    assert_eq!(moved["to"]["number"], 2, "{moved}");
    assert_eq!(moved["changed"], true, "{moved}");
    let there = forge
        .ok(&tool("site", ISSUES_ID, "get"), json!({"number": 2}))
        .await;
    assert_eq!(there["issue"]["title"], "Wrongly filed", "{there}");
    assert_eq!(there["issue"]["body"], "Belongs to the site.", "{there}");
    assert_eq!(
        there["issue"]["author"], filed["issue"]["author"],
        "{there}"
    );
    assert_eq!(there["comments"][0]["body"], "Still happening.", "{there}");
    let original = forge
        .ok(&tool("", ISSUES_ID, "get"), json!({"number": number}))
        .await;
    assert_eq!(original["issue"]["state"], "closed", "{original}");
    let note = original["comments"]
        .as_array()
        .and_then(|c| c.last())
        .and_then(|c| c["body"].as_str())
        .unwrap_or_default();
    assert_eq!(moved["to"]["key"], "WEB-2");
    assert!(note.contains("project site WEB-2"), "{original}");
    assert!(
        note.contains("/acme/mono/-/p/site/x/issues.tartan.rawkode.academy/2"),
        "{note}"
    );

    // No new issue or version when only the prefix and directory change.
    let updated = site_config("SITE");
    let mut renamed: Vec<_> = same
        .iter()
        .copied()
        .filter(|(p, _)| !p.starts_with("site/"))
        .collect();
    renamed.push(("apps/web/env.cue", "package cuenv\nname: \"site\"\n"));
    renamed.push(("apps/web/tartan.cue", &updated));
    let sha = forge.push_files("acme/mono", &renamed).await;
    assert_eq!(completed(&sha).await["state"], "ready");
    let renamed_issue = forge
        .ok(&tool("site", ISSUES_ID, "get"), json!({"key":"web-2"}))
        .await;
    assert_eq!(renamed_issue["issue"]["key"], "SITE-2");
    assert_eq!(renamed_issue["issue"]["version"], there["issue"]["version"]);
    let url = format!("/acme/mono/-/p/site/x/{ISSUES_ID}/2");
    assert_eq!(
        forge
            .get(&format!("{REPO}/issue-references?keys=WEB-2,SITE-2"))
            .await,
        (200, json!({"WEB-2":url,"SITE-2":url}))
    );

    // Moving it again finds the issue moved before.
    let again = forge
        .ok(
            &format!("{REPO}/issues/{number}/move"),
            json!({"to": "site"}),
        )
        .await;
    assert_eq!(again["to"]["number"], 2, "{again}");
    assert_eq!(again["to"]["key"], "SITE-2");
    assert_eq!(again["changed"], false, "{again}");
    let replayed = forge
        .ok(&tool("site", ISSUES_ID, "get"), json!({"number": 2}))
        .await;
    assert_eq!(replayed["comments"], there["comments"]);
    assert_eq!(replayed["comments"].as_array().expect("comments").len(), 1);
    for field in ["body", "author", "createdAt"] {
        assert_eq!(replayed["comments"][0][field], comment["comment"][field]);
    }

    let (status, conflict) = forge
        .post(&format!("{REPO}/issues/{number}/move"), json!({"to":"api"}))
        .await;
    assert_eq!(status, 409, "{conflict}");
    let (status, copy) = forge
        .post(&tool("api", ISSUES_ID, "get"), json!({"number":2}))
        .await;
    assert_eq!(status, 404, "{copy}");

    // Each comment fits individually. Reject the whole move at export once the
    // encoded thread no longer fits, before the destination allocates a number.
    let large = forge
        .ok(
            &tool("", ISSUES_ID, "create"),
            json!({"title":"Long discussion"}),
        )
        .await;
    let large_number = large["issue"]["number"].as_u64().expect("number");
    for i in 0..21 {
        forge
            .ok(
                &tool("", ISSUES_ID, "comment"),
                json!({
                    "number": large_number, "body": format!("{i} {}", "x".repeat(19_000))
                }),
            )
            .await;
    }
    let (status, _) = forge
        .post(
            &format!("{REPO}/issues/{large_number}/move"),
            json!({"to":"site"}),
        )
        .await;
    assert_eq!(status, 400);
    let unchanged = forge
        .ok(&tool("", ISSUES_ID, "get"), json!({"number": large_number}))
        .await;
    assert_eq!(unchanged["issue"]["state"], "open");
    assert_eq!(
        unchanged["comments"].as_array().expect("comments").len(),
        21
    );
    let (status, _) = forge
        .post(&tool("site", ISSUES_ID, "get"), json!({"number": 3}))
        .await;
    assert_eq!(status, 404);

    // Nowhere to move to, or no such issue, answers 404 and changes nothing.
    let (status, _) = forge
        .post(
            &format!("{REPO}/issues/{number}/move"),
            json!({"to": "nope"}),
        )
        .await;
    assert_eq!(status, 404);
    let (status, _) = forge
        .post(
            &format!("{REPO}/projects/site/issues/99/move"),
            json!({"to": "api"}),
        )
        .await;
    assert_eq!(status, 404);

    // A project removed from the module goes, with its installations.
    push(&forge, false).await;
    forge
        .until(
            "site removed",
            async || forge.get(&format!("{REPO}/projects")).await.1,
            |list| names(list, "name") == ["api"],
        )
        .await;
    let (status, _) = forge.get(&scoped("site", "extensions")).await;
    assert_eq!(status, 404);
    let (status, _) = forge
        .post(&tool("site", ISSUES_ID, "list"), json!({}))
        .await;
    assert_eq!(status, 404);
    assert_eq!(
        names(&installed("api").await, "extension_id"),
        vec![ISSUES_ID, KANBAN_ID]
    );

    assert_eq!(
        forge
            .get(&format!("{REPO}/issue-references?keys=WEB-1"))
            .await,
        (200, json!({}))
    );
    // It comes back, with its issues, when its name does.
    push(&forge, true).await;
    forge
        .until(
            "site's Issues again",
            async || {
                forge
                    .post(&tool("site", ISSUES_ID, "list"), json!({"state": "all"}))
                    .await
                    .1
            },
            |list| list["issues"].as_array().is_some_and(|i| i.len() == 2),
        )
        .await;

    let restored = forge
        .ok(&tool("site", ISSUES_ID, "get"), json!({"key":"SITE-2"}))
        .await;
    assert_eq!(restored["issue"]["key"], "WEB-2");

    private_project_with_the_same_key(&forge).await;
    closing_stays_in_the_receiving_repository(&forge).await;
    imported_numbers_and_concurrent_creates(&forge).await;

    // Competing first claims must both fail. The previous project settings still apply.
    let conflicting = site_config("DUP");
    let mut clash: Vec<_> = same
        .iter()
        .copied()
        .filter(|(p, _)| !p.ends_with("/tartan.cue"))
        .collect();
    clash.push(("site/tartan.cue", &conflicting));
    clash.push(("services/api/tartan.cue", &conflicting));
    let conflict = forge.push_files("acme/mono", &clash).await;
    let partial = completed(&conflict).await;
    assert_eq!(partial["state"], "partial", "{partial}");
    assert!(partial["problems"].to_string().contains("DUP"), "{partial}");
    assert_eq!(
        forge
            .get(&format!("{REPO}/issue-references?keys=DUP-1"))
            .await,
        (200, json!({}))
    );
    let retained = forge
        .ok(&tool("site", ISSUES_ID, "get"), json!({"number":1}))
        .await;
    assert_eq!(retained["issue"]["key"], "WEB-1");

    // One malformed project must be visible without hiding the working installations.
    same.push(("broken/env.cue", "package cuenv\nname: \"NOT-VALID\"\n"));
    let broken = forge.push_files("acme/mono", &same).await;
    let partial = completed(&broken).await;
    assert_eq!(partial["state"], "partial", "{partial}");
    assert_eq!(partial["count"], 2);
    assert_eq!(partial["problemCount"], 1);
    assert!(
        partial["problems"][0]
            .as_str()
            .is_some_and(|s| s.contains("broken"))
    );
    same.push(("notes.md", "No CUE changes."));
    let retry = forge.push_files("acme/mono", &same).await;
    let rechecked = completed(&retry).await;
    assert_eq!(rechecked["state"], "partial");
    assert_eq!(rechecked["problems"], partial["problems"]);
    // Partial discoveries with problems are not digest-cached so retries always re-evaluate.
    assert_eq!(rechecked["mapCommit"], retry);
    check_resumable_move(&forge).await;
    check_competing_destinations(&forge).await;
    check_rename_during_move(&forge).await;
}

/// Lose the response after import. A retry must return the original number
/// and dropped properties without copying a later edit or appending two notes.
async fn check_resumable_move(forge: &Forge) {
    let (_, installations) = forge.get(&scoped("", "extensions")).await;
    let id = installations[0]["installation_id"]
        .as_str()
        .expect("repository installation");
    let created = forge
        .ok(
            &tool("site", ISSUES_ID, "create"),
            json!({"title":"Resume this move"}),
        )
        .await;
    let number = created["issue"]["number"].as_u64().expect("source number");
    forge
        .ok(
            &tool("site", ISSUES_ID, "update"),
            json!({"number":number, "properties":{"status":"done"}}),
        )
        .await;
    let reserve = tool("site", ISSUES_ID, "reserve-move");
    let args = json!({"number":number, "destination":"the repository","targetId":id});
    let reservation = forge.ok(&reserve, args.clone()).await;
    assert_eq!(reservation["issue"]["movedFrom"], format!("site#{number}"));
    assert_eq!(forge.ok(&reserve, args).await, reservation);
    let imported = forge.ok(&tool("", ISSUES_ID, "import"),json!({
        "source":"tartan", "transferId":reservation["transferId"], "issues":[reservation["issue"]]
    })).await;
    let target = imported["imported"][0].as_u64().expect("allocated number");
    assert_eq!(
        imported["dropped"][target.to_string()],
        json!(["status"]),
        "{imported}"
    );
    for (name, input) in [
        (
            "update",
            json!({"number":number, "title":"changed after import"}),
        ),
        ("comment", json!({"number":number, "body":"a late comment"})),
        (
            "moved",
            json!({"number":number, "to":"project api #2", "note":"wrong destination"}),
        ),
    ] {
        let (status, body) = forge.post(&tool("site", ISSUES_ID, name), input).await;
        assert_eq!(status, 409, "{name}: {body}");
    }
    let path = scoped("site", &format!("issues/{number}/move"));
    let (status, body) = forge.post(&path, json!({"to":"api"})).await;
    assert_eq!(status, 409, "{body}");
    let resumed = forge.ok(&path, json!({"to":""})).await;
    assert_eq!(resumed["changed"], true, "{resumed}");
    assert_eq!(resumed["to"]["number"], target);
    assert_eq!(resumed["dropped"], json!(["status"]));
    let replay = forge.ok(&path, json!({"to":""})).await;
    assert_eq!(replay["changed"], false);
    assert_eq!(replay["to"], resumed["to"]);
    assert_eq!(replay["dropped"], resumed["dropped"]);
    let original = forge
        .ok(&tool("site", ISSUES_ID, "get"), json!({"number":number}))
        .await;
    assert_eq!(original["comments"].as_array().expect("comments").len(), 1);
    let (_, events) = forge
        .get(&scoped(
            "site",
            &format!("extensions/{ISSUES_ID}/events?n=100"),
        ))
        .await;
    assert_eq!(
        events["events"]
            .as_array()
            .expect("events")
            .iter()
            .filter(|e| e["type"]
                .as_str()
                .is_some_and(|t| t.ends_with("issue.moved")))
            .count(),
        1
    );
}

async fn check_competing_destinations(forge: &Forge) {
    let created = forge
        .ok(
            &tool("", ISSUES_ID, "create"),
            json!({"title":"One destination"}),
        )
        .await;
    let number = created["issue"]["number"].as_u64().expect("number");
    let path = format!("{REPO}/issues/{number}/move");
    let (site, api) = tokio::join!(
        forge.post(&path, json!({"to":"site"})),
        forge.post(&path, json!({"to":"api"}))
    );
    let loser = match (site.0, api.0) {
        (200, 409) => "api",
        (409, 200) => "site",
        _ => panic!("expected one accepted move and one conflict: {site:?} {api:?}"),
    };
    let list = forge
        .ok(&tool(loser, ISSUES_ID, "list"), json!({"state":"all"}))
        .await;
    assert!(
        list["issues"]
            .as_array()
            .expect("issues")
            .iter()
            .all(|i| i["title"] != "One destination"),
        "a losing request imported a copy: {list}"
    );
}

/// A prefix can change after import commits but before the source sees a receipt.
async fn check_rename_during_move(forge: &Forge) {
    let created = forge
        .ok(
            &tool("", ISSUES_ID, "create"),
            json!({"title":"Rename in transit"}),
        )
        .await;
    let number = created["issue"]["number"].as_u64().expect("source number");
    let (_, site) = forge.get(&scoped("site", "extensions")).await;
    let id = site[0]["installation_id"]
        .as_str()
        .expect("site installation");
    let reservation = forge
        .ok(
            &tool("", ISSUES_ID, "reserve-move"),
            json!({"number":number, "destination":"project site", "targetId":id}),
        )
        .await;
    let imported = forge.ok(
        &tool("site", ISSUES_ID, "import"),
        json!({"source":"tartan", "transferId":reservation["transferId"], "issues":[reservation["issue"]]}),
    ).await;
    let target = imported["imported"][0].as_u64().expect("target number");
    assert_eq!(imported["key"], format!("WEB-{target}"));

    let config = site_config("SITE");
    let files = files(true);
    let updated: Vec<_> = files
        .iter()
        .map(|(p, c)| {
            (
                *p,
                if *p == "site/tartan.cue" {
                    config.as_str()
                } else {
                    c.as_str()
                },
            )
        })
        .collect();
    forge.push_files("acme/mono", &updated).await;
    let get = tool("site", ISSUES_ID, "get");
    let key = format!("SITE-{target}");
    forge
        .until(
            "new prefix on the imported issue",
            async || forge.post(&get, json!({"number":target})).await.1,
            |v| v["issue"]["key"] == key,
        )
        .await;

    let path = format!("{REPO}/issues/{number}/move");
    for changed in [true, false] {
        let result = forge.ok(&path, json!({"to":"site"})).await;
        assert_eq!(result["changed"], changed, "{result}");
        assert_eq!(result["to"]["number"], target);
        assert_eq!(result["to"]["key"], key);
    }
    let source = forge
        .ok(&tool("", ISSUES_ID, "get"), json!({"number":number}))
        .await;
    let comments = source["comments"].as_array().expect("comments");
    assert_eq!(comments.len(), 1, "{source}");
    assert!(
        comments[0]["body"]
            .as_str()
            .is_some_and(|body| body.contains(&format!("project site {key}"))),
        "{source}"
    );
}

async fn private_project_with_the_same_key(forge: &Forge) {
    // The same spelling belongs to another project in a private repository. Anonymous
    // readers learn nothing of its URL.
    forge
        .ok("/-/api/tree/acme", json!({"kind":"repo","slug":"wiki"}))
        .await;
    let root = format!("{ROOT}\nprivate: true\n");
    let module = repository_module();
    forge
        .push_files(
            "acme/wiki",
            &[
                ("cue.mod/module.cue", &module),
                ("tartan.cue", &root),
                ("docs/env.cue", "package cuenv\nname: \"docs\"\n"),
                ("docs/tartan.cue", &site_config("WEB")),
            ],
        )
        .await;
    let wiki = "/-/api/tree/acme/wiki/-";
    let project = format!("{wiki}/projects/docs/extensions");
    forge
        .until(
            "private wiki Issues",
            async || forge.get(&project).await.1,
            |list| names(list, "extension_id") == [ISSUES_ID],
        )
        .await;
    forge
        .ok(
            &format!("{project}/{ISSUES_ID}/tools/create"),
            json!({"title":"Private"}),
        )
        .await;
    let path = format!("{wiki}/issue-references?keys=WEB-1");
    assert_eq!(
        forge.get(&path).await,
        (
            200,
            json!({"WEB-1":format!("/acme/wiki/-/p/docs/x/{ISSUES_ID}/1")})
        )
    );
    let guest = forge
        .http
        .get(format!("{}{path}", forge.base))
        .send()
        .await
        .expect("guest read");
    assert!(matches!(guest.status().as_u16(), 401 | 403 | 404));
    assert!(!guest.text().await.expect("body").contains("/p/docs/"));
}

async fn closing_stays_in_the_receiving_repository(forge: &Forge) {
    // Multiple spellings resolve to one eligible issue. A foreign path cannot close WEB-2.
    let owner = common::account(&forge.base, &forge.identity.devnet, &forge.identity.owner).await;
    let old = forge.head("acme/mono").expect("head");
    let nobody = common::account(
        &forge.base,
        &forge.identity.devnet,
        &common::subject_ref("bob"),
    )
    .await;
    let refused = land(forge, &old, &nobody, "Closes: WEB-2", 1).await;
    closing_notice(forge, "does not have permission").await;
    let oversized = land(forge, &refused, &owner, "Closes: WEB-2", 501).await;
    closing_notice(forge, "500-commit").await;
    let repo_issue = forge
        .ok(
            &tool("", ISSUES_ID, "create"),
            json!({"title":"Close from a landed commit"}),
        )
        .await;
    let number = repo_issue["issue"]["number"]
        .as_u64()
        .expect("allocated issue");
    let message = format!(
        "Squash the fix\n\nCloses: Site#1\nCloses: WEB-1\nCloses: acme/mono#SITE-1\nCloses: acme/wiki#WEB-1\nCloses: acme/wiki#WEB-2\nCloses: api#1\nCloses: #{number}"
    );
    let landed = land(forge, &oversized, &owner, &message, 1).await;
    forge
        .until(
            "repository close",
            async || {
                forge
                    .post(&tool("", ISSUES_ID, "get"), json!({"number":number}))
                    .await
                    .1
            },
            |got| got["issue"]["state"] == "closed",
        )
        .await;
    let closed = forge
        .until(
            "closed by the lander",
            async || {
                forge
                    .post(&tool("site", ISSUES_ID, "get"), json!({"number":1}))
                    .await
                    .1
            },
            |got| got["issue"]["state"] == "closed",
        )
        .await;
    assert_eq!(closed["comments"].as_array().expect("comments").len(), 1);
    assert_eq!(closed["comments"][0]["author"]["id"], owner);
    assert!(
        closed["comments"][0]["body"]
            .as_str()
            .expect("body")
            .contains(&landed)
    );
    for (project, n) in [("api", 1), ("site", 2)] {
        let untouched = forge
            .ok(&tool(project, ISSUES_ID, "get"), json!({"number":n}))
            .await;
        assert_eq!(untouched["issue"]["state"], "open");
    }

    // The closed local issue still resolves, while the other WEB-1 remains open.
    assert_eq!(
        forge
            .get(&format!("{REPO}/issue-references?keys=WEB-1"))
            .await,
        (
            200,
            json!({"WEB-1":format!("/acme/mono/-/p/site/x/{ISSUES_ID}/1")})
        )
    );
    let wiki = format!("/-/api/tree/acme/wiki/-/projects/docs/extensions/{ISSUES_ID}/tools/get");
    let other = forge.ok(&wiki, json!({"key":"WEB-1"})).await;
    assert_eq!(other["issue"]["state"], "open", "{other}");
    assert_eq!(other["comments"], json!([]));
}

async fn imported_numbers_and_concurrent_creates(forge: &Forge) {
    let import = tool("site", ISSUES_ID, "import");
    let batch = json!({"source":"github","issues":[
        {"number":7,"title":"Existing gap","author":"pat","createdAt":1000},
        {"number":42,"title":"Already closed","author":"pat","createdAt":2000,"state":"closed"}
    ]});
    let first = forge.ok(&import, batch.clone()).await;
    let retry = forge.ok(&import, batch).await;
    assert_eq!(first["imported"], json!([7, 42]));
    assert_eq!(retry["skipped"], json!([7, 42]));
    let get = tool("site", ISSUES_ID, "get");
    let imported = forge.ok(&get, json!({"key":"SITE-42"})).await;
    assert_eq!(imported["issue"]["number"], 42);
    assert_eq!(imported["issue"]["key"], "WEB-42");
    assert_eq!(imported["issue"]["state"], "closed");

    let create = tool("site", ISSUES_ID, "create");
    let (a, b) = tokio::join!(
        forge.ok(&create, json!({"title":"One request"})),
        forge.ok(&create, json!({"title":"Another request"}))
    );
    let mut numbers = [a, b].map(|result| {
        let issue = &result["issue"];
        let n = issue["number"].as_u64().expect("numeric issue number");
        assert_eq!(issue["key"], format!("WEB-{n}"));
        n
    });
    numbers.sort();
    assert_eq!(numbers, [43, 44]);
}
