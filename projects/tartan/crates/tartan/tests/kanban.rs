//! Kanban boards over a repository's issues, configured in its committed CUE: the
//! repository's module depends on `tartan.rawkode.academy/types`, Issues' module and Kanban's module, which
//! the forge serves from its own registry, and its `tartan.cue` installs both extensions through
//! their `#Extension`s, with boards whose columns, lanes and groups are Issues' properties. Cards
//! follow Issues' events; moving a card updates the issue through Kanban's permitted call.
//!
//! Needs `RIVET_ENGINE_BINARY_PATH`, `TARTAN_EXTENSION_MODULES`, `TARTAN_MODULE_SOURCE`,
//! `CUE_REGISTRY` and `CUE_BIN` (see `scripts/e2e.sh`).

mod common;

use std::time::Duration;

use common::{Forge, repository_module};
use serde_json::{Value, json};

/// Issues' entry: the repository's typed properties.
const ISSUES: &str = r#"
extensions: "issues.tartan.rawkode.academy": issues.#Extension & {settings: properties: {
	status: types.#Select & {
		options: ["todo", "doing", "done"]
		labels: {todo: "To do", doing: "In progress", done: "Done"}
		default: "todo"
	}
	priority: types.#Select & {options: ["p1", "p2", "p3"], labels: p1: "Urgent"}
	labels:   types.#MultiSelect & {options: ["bug", "docs"]}
	owner:    types.#Person
	estimate: types.#Number & {min: 0}
	summary:  types.#ShortText & {maxLength: 2, default: "é🐙"}
	notes:    types.#LongText & {default: "No local limit"}
}}
"#;

/// Kanban's entry: a board with lanes by priority and groups by project, a project's board
/// with some status columns, lanes by a multi-select and groups by a person, and a state board.
const KANBAN: &str = r#"
let props = extensions."issues.tartan.rawkode.academy".settings.properties

extensions: "kanban.tartan.rawkode.academy": kanban.#Extension & {
	#issues: extensions."issues.tartan.rawkode.academy"
	settings: boards: {
		triage: {name: "Triage", columns: props.status, lanes: props.priority, group: "project"}
		lsp: {
			name:    "Language server"
			project: "crates/lsp"
			columns: {property: props.status, values: ["todo", "done"]}
			lanes:   props.labels
			group:   props.owner
		}
		open: {columns: "state", lanes: "project"}
	}
}
"#;

/// The repository's configuration: its module, and `tartan.cue` with `entries`.
fn config(entries: &str) -> Vec<(String, String)> {
    vec![
        ("cue.mod/module.cue".to_owned(), repository_module()),
        (
            "tartan.cue".to_owned(),
            format!(
                "package tartan\n\nimport (\n\t\"tartan.rawkode.academy/types\"\n\t\"tartan.rawkode.academy/issues\"\n\t\"tartan.rawkode.academy/kanban\"\n)\n\n// Keeps every import used whichever entries are written.\n_uses: [types.#Property, issues.#Extension, kanban.#Extension]\n{entries}"
            ),
        ),
    ]
}

async fn push(forge: &Forge, repo: &str, files: &[(String, String)]) {
    let files: Vec<(&str, &str)> = files
        .iter()
        .map(|(p, c)| (p.as_str(), c.as_str()))
        .collect();
    forge.push_files(repo, &files).await;
}

/// Waits for a `config.refused` event whose problems mention `problem`. Refusals are matched
/// by their problem, not counted: actors an earlier test process left on the same engine can
/// be woken by this one and report to its subscribers too.
async fn refusal(forge: &Forge, problem: &str) {
    forge
        .until(
            &format!("a refused configuration: {problem}"),
            async || Value::from(forge.received("config").await),
            |events| {
                events.as_array().is_some_and(|e| {
                    e.iter().any(|e| {
                        e["type"] == "config.refused"
                            && e["data"]["problems"].to_string().contains(problem)
                    })
                })
            },
        )
        .await;
}

/// A board view as `lane / column / group: #numbers`, one entry per non-empty group, with `-`
/// for a null value.
fn layout(view: &Value) -> Vec<String> {
    let text = |value: &Value| value.as_str().unwrap_or("-").to_owned();
    let mut out = Vec::new();
    for lane in view["lanes"].as_array().into_iter().flatten() {
        for cell in lane["cells"].as_array().into_iter().flatten() {
            for group in cell["groups"].as_array().into_iter().flatten() {
                let cards: Vec<String> = group["cards"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|card| format!("#{}", card["number"]))
                    .collect();
                if !cards.is_empty() {
                    out.push(format!(
                        "{} / {} / {}: {}",
                        text(&lane["value"]),
                        text(&cell["column"]),
                        text(&group["value"]),
                        cards.join(" ")
                    ));
                }
            }
        }
    }
    out
}

fn card_count(view: &Value) -> usize {
    view["lanes"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|lane| lane["cells"].as_array().into_iter().flatten())
        .flat_map(|cell| cell["groups"].as_array().into_iter().flatten())
        .map(|group| group["cards"].as_array().map_or(0, Vec::len))
        .sum()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs the first-party modules, the module registries and a Rivet engine; run scripts/e2e.sh"]
async fn boards_from_a_repository_configuration_importing_the_modules() {
    let forge = Forge::start("kanban-test").await;
    let (status, _) = forge
        .put("/-/api/subscribers/config", json!({"pattern": "config.*"}))
        .await;
    assert_eq!(status, 204);
    forge
        .ok("/-/api/tree", json!({"kind": "group", "slug": "acme"}))
        .await;
    for repo in ["api", "web"] {
        forge
            .ok("/-/api/tree/acme", json!({"kind": "repo", "slug": repo}))
            .await;
    }

    let report = forge.sync_extension_modules().await;
    let mut registered = report.registered.clone();
    registered.sort();
    assert_eq!(
        registered,
        vec![
            "issues.tartan.rawkode.academy@0.11.1",
            "kanban.tartan.rawkode.academy@0.4.3"
        ],
        "{report:?}"
    );

    // Kanban without the Issues it requires is refused, and installs nothing.
    push(
        &forge,
        "acme/web",
        &config(
            "extensions: \"kanban.tartan.rawkode.academy\": kanban.#Extension & {settings: boards: open: columns: \"state\"}\n",
        ),
    )
    .await;
    refusal(
        &forge,
        "kanban.tartan.rawkode.academy requires issues.tartan.rawkode.academy",
    )
    .await;
    assert!(forge.installed("acme/web").await.is_empty());

    // The owner's forge account, which her token and sessions act as.
    let alice = common::account(&forge.base, &forge.identity.devnet, &forge.identity.owner).await;

    // Issues alone first: an issue filed before Kanban is installed still reaches its boards.
    push(&forge, "acme/api", &config(ISSUES)).await;
    forge
        .until_installed("acme/api", &["issues.tartan.rawkode.academy@0.11.1"])
        .await;
    let issues_tool = |tool: &str| {
        format!("/-/api/tree/acme/api/-/extensions/issues.tartan.rawkode.academy/tools/{tool}")
    };
    let created = forge
        .ok(
            &issues_tool("create"),
            json!({
                "title": "LSP crash",
                "project": "crates/lsp",
                "properties": {"priority": "p1", "labels": ["bug"], "owner": alice}
            }),
        )
        .await;
    assert_eq!(
        created["issue"]["properties"]["status"], "todo",
        "{created}"
    );
    // A local limit counts characters rather than bytes. A missing limit does not
    // make a default incomplete when the native evaluator loads this configuration.
    assert_eq!(created["issue"]["properties"]["summary"], "é🐙");
    assert_eq!(created["issue"]["properties"]["notes"], "No local limit");
    // The owner's token is an agent acting for her account (spec: extension-runtime).
    let author = &created["issue"]["author"];
    assert_eq!(author["kind"], "agent", "{created}");
    assert!(
        author["id"]
            .as_str()
            .is_some_and(|id| id.starts_with("token:")),
        "{created}"
    );
    assert_eq!(author["onBehalfOf"], json!(alice), "{created}");

    push(&forge, "acme/api", &config(&format!("{ISSUES}{KANBAN}"))).await;
    forge
        .until_installed(
            "acme/api",
            &[
                "issues.tartan.rawkode.academy@0.11.1",
                "kanban.tartan.rawkode.academy@0.4.3",
            ],
        )
        .await;
    for (title, properties) in [
        (
            "API docs",
            json!({"status": "doing", "priority": "p2", "labels": ["docs", "bug"]}),
        ),
        ("Release notes", json!({"status": "done", "estimate": 3})),
    ] {
        forge
            .ok(
                &issues_tool("create"),
                json!({"title": title, "properties": properties}),
            )
            .await;
    }

    open_issue_counts(&forge, &issues_tool).await;

    let kanban = |tool: &str| {
        format!("/-/api/tree/acme/api/-/extensions/kanban.tartan.rawkode.academy/tools/{tool}")
    };
    let listed = forge.ok(&kanban("list_boards"), json!({})).await;
    assert_eq!(
        listed,
        json!({
            "boards": [
                {"id": "lsp", "name": "Language server", "project": "crates/lsp"},
                {"id": "open", "name": "open", "project": null},
                {"id": "triage", "name": "Triage", "project": null},
            ],
            "invalid": [],
        })
    );

    let board_until = async |id: &str, done: &dyn Fn(&Value) -> bool| {
        forge
            .until(
                &format!("board {id}"),
                async || forge.ok(&kanban("board"), json!({"board": id})).await,
                done,
            )
            .await
    };

    // Lanes by priority, every option and then "None"; columns titled by the labels; groups
    // by project.
    let triage = board_until("triage", &|view| card_count(view) == 3).await;
    assert_eq!(
        triage["board"]["columns"],
        json!([
            {"value": "todo", "title": "To do"},
            {"value": "doing", "title": "In progress"},
            {"value": "done", "title": "Done"},
        ])
    );
    assert_eq!(triage["board"]["lanes"], json!({"by": "priority"}));
    assert_eq!(triage["board"]["group"], json!({"by": "project"}));
    let lanes: Vec<(Value, Value)> = triage["lanes"]
        .as_array()
        .expect("lanes")
        .iter()
        .map(|lane| (lane["value"].clone(), lane["title"].clone()))
        .collect();
    assert_eq!(
        lanes,
        vec![
            (json!("p1"), json!("Urgent")),
            (json!("p2"), json!("p2")),
            (json!("p3"), json!("p3")),
            (Value::Null, json!("None")),
        ]
    );
    assert_eq!(
        layout(&triage),
        vec![
            "p1 / todo / crates/lsp: #1",
            "p2 / doing / -: #2",
            "- / done / -: #3",
        ]
    );

    // A project's board: only its issues, some columns, lanes by a multi-select, groups by a
    // person.
    let lsp = board_until("lsp", &|view| card_count(view) == 1).await;
    assert_eq!(
        lsp["board"]["columns"],
        json!([{"value": "todo", "title": "To do"}, {"value": "done", "title": "Done"}])
    );
    // A person group is keyed by the account and names it, so the web UI labels it by handle
    // or name.
    assert_eq!(layout(&lsp), vec![format!("bug / todo / {alice}: #1")]);
    assert_eq!(
        lsp["lanes"][0]["cells"][0]["groups"][0]["person"],
        json!(alice),
        "{lsp}"
    );

    // A state board with lanes by project.
    let open = board_until("open", &|view| card_count(view) == 3).await;
    assert_eq!(
        layout(&open),
        vec!["crates/lsp / open / -: #1", "- / open / -: #2 #3"]
    );

    // Moving a card sets the column's property through Issues' update.
    let moved = forge
        .ok(
            &kanban("move"),
            json!({"board": "triage", "number": 1, "column": "done"}),
        )
        .await;
    assert_eq!(moved["card"]["properties"]["status"], "done", "{moved}");
    let issue = forge.ok(&issues_tool("get"), json!({"number": 1})).await;
    assert_eq!(issue["issue"]["properties"]["status"], "done", "{issue}");
    assert_eq!(issue["issue"]["version"], 2, "{issue}");
    let triage = board_until("triage", &|view| {
        layout(view).contains(&"p1 / done / crates/lsp: #1".to_owned())
    })
    .await;
    assert_eq!(card_count(&triage), 3);

    // On a state board, moving a card closes the issue.
    forge
        .ok(
            &kanban("move"),
            json!({"board": "open", "number": 3, "column": "closed"}),
        )
        .await;
    let closed = forge.ok(&issues_tool("get"), json!({"number": 3})).await;
    assert_eq!(closed["issue"]["state"], "closed", "{closed}");

    // Moves to no column of the board, or of an issue outside the board's project, are refused.
    let (status, body) = forge
        .post(
            &kanban("move"),
            json!({"board": "triage", "number": 2, "column": "blocked"}),
        )
        .await;
    assert_eq!(status, 400, "{body}");
    let (status, body) = forge
        .post(
            &kanban("move"),
            json!({"board": "lsp", "number": 2, "column": "done"}),
        )
        .await;
    assert_eq!(status, 404, "{body}");
    let untouched = forge.ok(&issues_tool("get"), json!({"number": 2})).await;
    assert_eq!(untouched["issue"]["properties"]["status"], "doing");

    // As with cue export, rejecting an overlong default keeps the last good board.
    let overlong = ISSUES.replace("é🐙", "é🐙a");
    assert_ne!(overlong, ISSUES);
    push(&forge, "acme/api", &config(&format!("{overlong}{KANBAN}"))).await;
    refusal(&forge, "properties.summary").await;
    assert_eq!(forge.ok(&kanban("list_boards"), json!({})).await, listed);

    // A board whose columns are not one of Issues' select properties fails evaluation, so the
    // configuration is refused and the boards stay as they were.
    let lookalike = KANBAN.replace(
        "columns: props.status, lanes",
        "columns: types.#Select & {options: [\"todo\", \"review\", \"done\"]}, lanes",
    );
    assert_ne!(lookalike, KANBAN);
    push(&forge, "acme/api", &config(&format!("{ISSUES}{lookalike}"))).await;
    refusal(&forge, "boards.triage.columns").await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let listed_again = forge.ok(&kanban("list_boards"), json!({})).await;
    assert_eq!(listed_again, listed);

    // What `cue export` refuses as incomplete is refused too: a board without columns, and a
    // select property without options.
    let no_columns = KANBAN.replace(
        "open: {columns: \"state\", lanes: \"project\"}",
        "open: {columns: \"state\", lanes: \"project\"}\n\t\tbare: name: \"No columns\"",
    );
    assert_ne!(no_columns, KANBAN);
    push(
        &forge,
        "acme/api",
        &config(&format!("{ISSUES}{no_columns}")),
    )
    .await;
    refusal(&forge, "boards.bare.columns is not concrete").await;
    let no_options = ISSUES.replace(
        "estimate: types.#Number & {min: 0}",
        "estimate: types.#Number & {min: 0}\n\tblank: types.#Select",
    );
    assert_ne!(no_options, ISSUES);
    push(
        &forge,
        "acme/api",
        &config(&format!("{no_options}{KANBAN}")),
    )
    .await;
    refusal(&forge, "properties.blank.options").await;

    // CUE cannot tell that #issues is the repository's Issues entry, so Kanban checks each board
    // against the properties the installed Issues lists: a board over a property Issues does not
    // have is invalid, and the other boards still work.
    let unbound = r#"
extensions: "kanban.tartan.rawkode.academy": kanban.#Extension & {
	#issues: issues.#Extension & {settings: properties: phase: types.#Select & {options: ["a", "b"]}}
	settings: boards: {
		phases: {columns: #issues.settings.properties.phase}
		open: {columns: "state", lanes: "project"}
	}
}
"#;
    push(&forge, "acme/api", &config(&format!("{ISSUES}{unbound}"))).await;
    let boards = forge
        .until(
            "the board over another Issues entry is invalid",
            async || forge.ok(&kanban("list_boards"), json!({})).await,
            |listed| listed["invalid"].as_array().is_some_and(|i| !i.is_empty()),
        )
        .await;
    assert_eq!(
        boards,
        json!({
            "boards": [{"id": "open", "name": "open", "project": null}],
            "invalid": [{
                "id": "phases",
                "problem": "columns: Issues on this repository has no property phase",
            }],
        })
    );
    let (status, body) = forge
        .post(
            &kanban("move"),
            json!({"board": "phases", "number": 1, "column": "a"}),
        )
        .await;
    assert_eq!(status, 400, "{body}");

    // Signed in, she is herself.
    let session = common::sign_in(&forge.base, "alice.test", "/", None)
        .await
        .session();
    let by_person: serde_json::Value = common::browser()
        .post(format!(
            "{}{}",
            forge.base,
            "/-/api/tree/acme/api/-/extensions/issues.tartan.rawkode.academy/tools/create"
        ))
        .header("cookie", format!("tartan_session={session}"))
        .header("origin", &forge.base)
        .json(&json!({"title": "Filed in the browser", "properties": {"status": "done"}}))
        .send()
        .await
        .expect("answers")
        .json()
        .await
        .expect("json");
    assert_eq!(
        by_person["issue"]["author"],
        json!({"kind": "user", "id": alice}),
        "{by_person}"
    );

    // A reader (readers: "signed_in") calls the tools the manifests declare `access: "read"`,
    // read-only, including Kanban's board, which calls Issues; tools that write are refused
    // with the read-only explanation.
    let open = forge
        .gateway(tartan_config::deployment::Readers::SignedIn, Vec::new())
        .await;
    let bob = common::sign_in(&open, "bob.test", "/", None)
        .await
        .session();
    let as_bob = async |path: String, body: Value| {
        let response = common::browser()
            .post(format!("{open}{path}"))
            .header("cookie", format!("tartan_session={bob}"))
            .header("origin", &open)
            .json(&body)
            .send()
            .await
            .expect("answers");
        let status = response.status().as_u16();
        (status, response.json::<Value>().await.unwrap_or_default())
    };
    let (status, listed) = as_bob(issues_tool("list"), json!({})).await;
    assert_eq!(status, 200, "{listed}");
    let (status, board) = as_bob(kanban("board"), json!({"board": "open"})).await;
    assert_eq!(status, 200, "{board}");
    for (path, body) in [
        (issues_tool("create"), json!({"title": "By a reader"})),
        (
            kanban("move"),
            json!({"board": "open", "number": 1, "column": "done"}),
        ),
    ] {
        let (status, refusal) = as_bob(path, body).await;
        assert_eq!(status, 403, "{refusal}");
        assert!(refusal.to_string().contains("read-only"), "{refusal}");
    }

    // Contributions (spec: extension-contributions): the owner sees both extensions' pages,
    // actions and badges; a reader sees the pages but no action, and renders without intents.
    let contributions = "/-/api/tree/acme/api/-/contributions";
    let (status, owned) = forge.get(contributions).await;
    assert_eq!(status, 200, "{owned}");
    assert_eq!(owned["catalogue"], "tartan-slots@1");
    let ids = |view: &Value, list: &str| -> Vec<String> {
        view[list]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|c| c["id"].as_str().map(str::to_owned))
            .collect()
    };
    assert_eq!(
        ids(&owned, "contributions"),
        vec!["issues-tab", "issue-page", "new-issue-page", "boards"],
        "{owned}"
    );
    let tab = &owned["contributions"][0];
    assert_eq!(tab["render"], "issues");
    assert_eq!(tab["page"]["route"], "");
    assert!(tab["badge"].is_number(), "{tab}");
    assert_eq!(
        ids(&owned, "actions"),
        vec!["create", "update", "close", "reopen", "comment", "move"]
    );
    let response = common::browser()
        .get(format!("{open}{contributions}"))
        .header("cookie", format!("tartan_session={bob}"))
        .send()
        .await
        .expect("answers");
    assert_eq!(response.status().as_u16(), 200);
    let read: Value = response.json().await.expect("json");
    assert_eq!(ids(&read, "contributions").len(), 3, "{read}");
    assert!(ids(&read, "actions").is_empty(), "{read}");
    assert_eq!(read["rights"], json!(["read"]));

    let render = |extension: &str, name: &str| {
        format!("/-/api/tree/acme/api/-/extensions/{extension}/render/{name}")
    };
    let kanban_id = "kanban.tartan.rawkode.academy";
    let owned_board = forge
        .ok(&render(kanban_id, "boards"), json!({"route": "open"}))
        .await;
    let board_of = |doc: &Value| -> Value {
        doc["root"]["children"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|node| node["t"] == "board")
            .cloned()
            .unwrap_or(Value::Null)
    };
    let board_node = board_of(&owned_board);
    assert_eq!(board_node["t"], "board", "{owned_board}");
    assert_eq!(board_node["onMove"]["id"], "move");
    let (status, read_board) = as_bob(render(kanban_id, "board"), json!({"route": "open"})).await;
    assert_eq!(status, 200, "{read_board}");
    assert_eq!(board_of(&read_board)["t"], "board", "{read_board}");
    assert!(
        board_of(&read_board).get("onMove").is_none(),
        "{read_board}"
    );
    let moved = forge
        .ok(
            "/-/api/tree/acme/api/-/extensions/kanban.tartan.rawkode.academy/actions/move",
            json!({"payload": {"board": "open", "number": 1, "column": "closed"}, "contribution": "board"}),
        )
        .await;
    assert_eq!(moved["invalidate"], json!(["board"]), "{moved}");
    let (status, refused) = forge
        .post(
            "/-/api/tree/acme/api/-/extensions/kanban.tartan.rawkode.academy/actions/move",
            json!({"payload": {"board": "open", "number": 1}}),
        )
        .await;
    assert_eq!(status, 400, "the payload misses column: {refused}");
    // Moving issue 1 to the closed column closed it, and the counts follow.
    open_issue_counts(&forge, &issues_tool).await;
    let (status, updated) = forge.get(contributions).await;
    assert_eq!(status, 200, "{updated}");
    assert_eq!(
        updated["contributions"][0]["badge"].as_u64(),
        tab["badge"].as_u64().and_then(|count| count.checked_sub(1)),
        "a warm manifest cache still reads the live badge: {updated}"
    );
    let issue_page = forge
        .ok(
            &render("issues.tartan.rawkode.academy", "issue"),
            json!({"route": "1"}),
        )
        .await;
    assert!(
        issue_page.to_string().contains("markdownEditor"),
        "{issue_page}"
    );

    participants(&forge, &issues_tool).await;
    forge.stop().await;
}

/// Open-issue counts (spec tree-navigation, *Open-issue counts*): the repository, its group and
/// the top level each reach the number of issues Issues lists as open.
async fn open_issue_counts(forge: &Forge, issues_tool: &dyn Fn(&str) -> String) {
    let listed = forge
        .ok(&issues_tool("list"), json!({"state": "open", "limit": 100}))
        .await;
    let open = listed["issues"]
        .as_array()
        .map(Vec::len)
        .expect("issues are listed");
    let open = json!(open);
    let child = |view: &Value, slug: &str| {
        view["children"]
            .as_array()
            .and_then(|children| children.iter().find(|child| child["slug"] == slug))
            .map(|child| child["open_issues"].clone())
            .unwrap_or(Value::Null)
    };
    forge
        .until(
            &format!("{open} open issues rolled up"),
            async || {
                let (_, repo) = forge.get("/-/api/tree/acme/api").await;
                let (_, group) = forge.get("/-/api/tree/acme").await;
                let (_, top) = forge.get("/-/api/tree").await;
                json!({
                    "repo": repo["open_issues"],
                    "in_group": child(&group, "api"),
                    "group": group["open_issues"],
                    "at_top": child(&top, "acme"),
                    "total": top["open_issues"],
                })
            },
            |seen| {
                ["repo", "in_group", "group", "at_top", "total"]
                    .iter()
                    .all(|key| seen[*key] == open)
            },
        )
        .await;
}

/// Participants (spec forge-access, *Participants*): on a private forge, carol, listed in
/// `participants`, reads, opens issues and comments, but sets no properties and closes nothing;
/// bob, listed nowhere, is refused. Reading never spends her budget, and opening and commenting
/// do until the gateway answers 429.
async fn participants(forge: &Forge, issues_tool: &dyn Fn(&str) -> String) {
    use tartan_config::deployment::Readers;
    let carol_did = forge
        .identity
        .devnet
        .did("carol.test")
        .await
        .expect("carol");
    let joining = forge
        .gateway_participating(
            Readers::Owners,
            Readers::Listed(vec![carol_did.parse().expect("a DID")]),
        )
        .await;
    let carol = common::sign_in(&joining, "carol.test", "/", None)
        .await
        .session();
    let bob = common::sign_in(&joining, "bob.test", "/", None)
        .await
        .session();
    let as_who = async |session: &str, path: String, body: Option<Value>| {
        let request = match body {
            Some(body) => common::browser()
                .post(format!("{joining}{path}"))
                .json(&body),
            None => common::browser().get(format!("{joining}{path}")),
        };
        let response = request
            .header("cookie", format!("tartan_session={session}"))
            .header("origin", &joining)
            .send()
            .await
            .expect("answers");
        let status = response.status().as_u16();
        (status, response.json::<Value>().await.unwrap_or_default())
    };
    let carol_account = common::account(&joining, &forge.identity.devnet, &carol_did).await;

    let (status, me) = as_who(&carol, "/-/api/me".to_owned(), None).await;
    assert_eq!(
        (status, me["rights"].clone()),
        (200, json!(["read", "participate"]))
    );

    let (status, opened) = as_who(
        &carol,
        issues_tool("create"),
        Some(json!({"title": "Typo in the README"})),
    )
    .await;
    assert_eq!(status, 200, "{opened}");
    assert_eq!(
        opened["issue"]["author"],
        json!({"kind": "user", "id": carol_account}),
        "{opened}"
    );
    let number = opened["issue"]["number"].clone();
    let (status, refusal) = as_who(
        &carol,
        issues_tool("create"),
        Some(json!({"title": "Typed", "properties": {"priority": "p1"}})),
    )
    .await;
    assert_eq!(status, 403, "{refusal}");
    assert!(refusal.to_string().contains("properties"), "{refusal}");
    let (status, commented) = as_who(
        &carol,
        issues_tool("comment"),
        Some(json!({"number": number, "body": "Seen on main too"})),
    )
    .await;
    assert_eq!(status, 200, "{commented}");
    let (status, acted) = as_who(
        &carol,
        "/-/api/tree/acme/api/-/extensions/issues.tartan.rawkode.academy/actions/comment"
            .to_owned(),
        Some(json!({"payload": {"number": number, "body": "And on the docs site"}})),
    )
    .await;
    assert_eq!(status, 200, "{acted}");
    let (status, got) = as_who(&carol, issues_tool("get"), Some(json!({"number": number}))).await;
    assert_eq!(status, 200, "{got}");
    let comments = got["comments"].as_array().cloned().unwrap_or_default();
    assert_eq!(comments.len(), 2, "{got}");
    assert_eq!(comments[0]["body"], "Seen on main too");
    assert_eq!(comments[0]["author"]["id"], json!(carol_account));

    // Closing is the owners' to do, by tool or by action; so is making a group.
    let (status, refusal) = as_who(
        &carol,
        issues_tool("close"),
        Some(json!({"number": number})),
    )
    .await;
    assert_eq!(status, 403, "{refusal}");
    assert!(
        refusal
            .to_string()
            .contains("participants may call only participate tools"),
        "{refusal}"
    );
    let (status, refusal) = as_who(
        &carol,
        "/-/api/tree/acme/api/-/extensions/issues.tartan.rawkode.academy/actions/close".to_owned(),
        Some(json!({"payload": {"number": number}})),
    )
    .await;
    assert_eq!(status, 403, "{refusal}");
    let (status, refusal) = as_who(
        &carol,
        "/-/api/tree".to_owned(),
        Some(json!({"kind": "group", "slug": "carols"})),
    )
    .await;
    assert_eq!(status, 403, "{refusal}");

    // She sees the new-issue page and the participate actions; bob, listed nowhere on this
    // private forge, cannot even read.
    let (status, offered) = as_who(
        &carol,
        "/-/api/tree/acme/api/-/contributions".to_owned(),
        None,
    )
    .await;
    assert_eq!(status, 200, "{offered}");
    let actions: Vec<&str> = offered["actions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|a| a["id"].as_str())
        .collect();
    assert_eq!(actions, vec!["create", "comment"], "{offered}");
    assert!(offered.to_string().contains("new-issue-page"), "{offered}");
    let (status, public_contributions) = as_who(
        &bob,
        "/-/api/tree/acme/api/-/contributions".to_owned(),
        None,
    )
    .await;
    assert_eq!(status, 200, "{public_contributions}");
    assert_eq!(public_contributions["rights"], json!(["read"]));
    let (status, refusal) = as_who(
        &bob,
        issues_tool("comment"),
        Some(json!({"number": number, "body": "me too"})),
    )
    .await;
    assert_eq!(status, 403, "{refusal}");
    let (status, _) = as_who(&bob, issues_tool("list"), Some(json!({}))).await;
    assert_eq!(status, 200);

    // Reading spends nothing: after four participating calls (the refused create counts), a
    // dozen reads leave six of her ten; then commenting runs out with 429.
    for _ in 0..12 {
        let (status, _) = as_who(&carol, issues_tool("get"), Some(json!({"number": number}))).await;
        assert_eq!(status, 200);
    }
    let mut accepted = 0;
    let refusal = loop {
        let (status, body) = as_who(
            &carol,
            issues_tool("comment"),
            Some(json!({"number": number, "body": format!("ping {accepted}")})),
        )
        .await;
        match status {
            200 => accepted += 1,
            429 => break body,
            other => panic!("comment answered {other}: {body}"),
        }
        assert!(accepted <= 8, "no limit after {accepted} comments");
    };
    // One token may have refilled while the test ran (one per 30 s).
    assert!(
        (6..=7).contains(&accepted),
        "{accepted} comments before 429"
    );
    assert!(refusal.to_string().contains("try again later"), "{refusal}");
}
