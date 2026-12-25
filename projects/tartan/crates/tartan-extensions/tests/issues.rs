//! The Issues extension (`issues.tartan.rawkode.academy`) runs on this host unchanged.
//!
//! Needs `TARTAN_ISSUES_PACKAGE`, a package directory from `scripts/build-extension.sh`.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use anyhow::Result;
use async_trait::async_trait;
use rusqlite::types::{Value as RowValue, ValueRef};
use serde_json::{Value, json};
use tartan_extensions::{
    Actor, ActorKind, CallEnvironment, CallLimits, ExtensionPackage, ExtensionRuntime, InstallMode,
    SlotContext, SqlBackend, SqlRows, SqlValue, apply_migrations,
};

/// An in-memory SQLite database.
struct MemorySql(Mutex<rusqlite::Connection>);

impl MemorySql {
    fn new() -> Arc<Self> {
        let connection = rusqlite::Connection::open_in_memory().expect("open SQLite");
        Arc::new(Self(Mutex::new(connection)))
    }
}

#[async_trait]
impl SqlBackend for MemorySql {
    async fn exec(&self, query: &str, params: Vec<SqlValue>) -> Result<SqlRows> {
        let connection = self.0.lock().expect("never poisoned");
        let mut statement = connection.prepare(query)?;
        let params: Vec<RowValue> = params
            .into_iter()
            .map(|value| match value {
                SqlValue::Null => RowValue::Null,
                SqlValue::Integer(v) => RowValue::Integer(v),
                SqlValue::Real(v) => RowValue::Real(v),
                SqlValue::Text(v) => RowValue::Text(v),
                SqlValue::Blob(v) => RowValue::Blob(v),
            })
            .collect();
        let columns: Vec<String> = statement
            .column_names()
            .into_iter()
            .map(str::to_owned)
            .collect();
        let width = columns.len();
        let mut rows = statement.query(rusqlite::params_from_iter(params))?;
        let mut values = Vec::new();
        while let Some(row) = rows.next()? {
            let mut out = Vec::with_capacity(width);
            for index in 0..width {
                out.push(match row.get_ref(index)? {
                    ValueRef::Null => SqlValue::Null,
                    ValueRef::Integer(v) => SqlValue::Integer(v),
                    ValueRef::Real(v) => SqlValue::Real(v),
                    ValueRef::Text(v) => SqlValue::Text(String::from_utf8_lossy(v).into_owned()),
                    ValueRef::Blob(v) => SqlValue::Blob(v.to_vec()),
                });
            }
            values.push(out);
        }
        drop(rows);
        // SQLite reports the last write's count; a query writes nothing.
        let rows_written = if width == 0 { connection.changes() } else { 0 };
        Ok(SqlRows {
            columns,
            values,
            rows_written,
        })
    }

    async fn exec_read_only(&self, query: &str, params: Vec<SqlValue>) -> Result<SqlRows> {
        self.0
            .lock()
            .expect("never poisoned")
            .pragma_update(None, "query_only", true)?;
        let result = self.exec(query, params).await;
        self.0
            .lock()
            .expect("never poisoned")
            .pragma_update(None, "query_only", false)?;
        result
    }

    async fn exec_script(&self, script: &str) -> Result<()> {
        self.0
            .lock()
            .expect("never poisoned")
            .execute_batch(script)?;
        Ok(())
    }
}

fn context() -> SlotContext {
    SlotContext {
        slot: Some("repo.tab".to_owned()),
        contribution: Some("issues".to_owned()),
        node: "node-1".to_owned(),
        repo: Some("repo-1".to_owned()),
        git_ref: None,
        path: None,
        entity: None,
        viewer: Some(Actor {
            kind: ActorKind::User,
            id: "alice".to_owned(),
            on_behalf_of: None,
        }),
        rights: vec!["read".to_owned(), "write".to_owned()],
        route: Vec::new(),
        mode: InstallMode::Enforce,
        extra: None,
    }
}

fn env(sql: &Arc<MemorySql>, limits: CallLimits) -> CallEnvironment {
    CallEnvironment {
        sql: sql.clone(),
        config: "{}".to_owned(),
        installation: "{}".to_owned(),
        limits,
        label: "issues.tartan.rawkode.academy@test".to_owned(),
        caller: None,
        git: None,
        builds: None,
        statements: None,
    }
}

fn package() -> ExtensionPackage {
    let dir = std::env::var("TARTAN_ISSUES_PACKAGE")
        .expect("TARTAN_ISSUES_PACKAGE names a package directory");
    ExtensionPackage::from_dir(&PathBuf::from(dir)).expect("a valid package")
}

#[tokio::test]
#[ignore = "needs TARTAN_ISSUES_PACKAGE; run scripts/e2e.sh"]
async fn issues_creates_lists_and_renders() {
    let package = package();
    assert_eq!(package.manifest.id, "issues.tartan.rawkode.academy");
    let runtime = ExtensionRuntime::new().expect("runtime");
    let component = runtime.compile(&package.component).expect("compile");
    let sql = MemorySql::new();
    apply_migrations(sql.as_ref(), &package.migrations)
        .await
        .expect("migrations");
    // Applying them again changes nothing.
    apply_migrations(sql.as_ref(), &package.migrations)
        .await
        .expect("migrations again");

    let limits = CallLimits::default();
    let init = component.init(env(&sql, limits)).await.expect("call init");
    assert!(init.result.is_ok(), "{:?}", init.result);

    let created = component
        .call_tool(
            env(&sql, limits),
            "create",
            &json!({"title": "The first issue", "body": "Hello"}).to_string(),
            &context(),
        )
        .await
        .expect("call create");
    let created: Value = serde_json::from_str(&created.result.expect("created")).expect("json");
    assert_eq!(created["issue"]["number"], 1);
    assert_eq!(created["issue"]["title"], "The first issue");

    let listed = component
        .call_tool(env(&sql, limits), "list", "{}", &context())
        .await
        .expect("call list");
    let listed: Value = serde_json::from_str(&listed.result.expect("listed")).expect("json");
    assert_eq!(listed["open"], 1);
    assert_eq!(listed["issues"][0]["title"], "The first issue");

    let page = component
        .render(env(&sql, limits), "issues", &context(), "{}")
        .await
        .expect("call render");
    let page: Value = serde_json::from_str(&page.result.expect("rendered")).expect("json");
    assert_eq!(page["v"], 2);
    // The list is a query node: the web pages through the `list` tool itself.
    assert!(page.to_string().contains(r#""tool":"list""#), "{page}");

    let mut issue_context = context();
    issue_context.slot = Some("repo.page".to_owned());
    issue_context.contribution = Some("issue".to_owned());
    issue_context.route = vec![("number".to_owned(), "1".to_owned())];
    let issue = component
        .render(env(&sql, limits), "issue", &issue_context, "{}")
        .await
        .expect("call render");
    let issue = issue.result.expect("rendered");
    assert!(issue.contains("The first issue"), "{issue}");
    assert!(issue.contains("markdownEditor"), "{issue}");

    let unknown = component
        .call_tool(env(&sql, limits), "nope", "{}", &context())
        .await
        .expect("call");
    assert!(unknown.result.is_err());
}

/// An existing installation has the first eight migrations recorded. Use that
/// schema to seed a historical thread before loading the new component.
#[tokio::test]
#[ignore = "needs TARTAN_ISSUES_PACKAGE; run scripts/e2e.sh"]
async fn reservations_preserve_a_thread_from_issues_0_14() {
    let package = package();
    let sql = MemorySql::new();
    let (previous, added) = package.migrations.split_at(8);
    assert_eq!(previous[7].0, "migrations/0008_commit_closures.sql");
    assert_eq!(added[0].0, "migrations/0009_move_receipts.sql");
    apply_migrations(sql.as_ref(), previous)
        .await
        .expect("0.14 schema");
    sql.0.lock().expect("database").execute_batch(
        "INSERT INTO issues(number, title, author_kind, author_id, created_at, updated_at, version)
             VALUES (7, 'Before upgrade', 'user', 'alice', 1, 3, 8);
         INSERT INTO comments(number, body, author_kind, author_id, created_at)
             VALUES (7, 'first', 'user', 'alice', 2), (7, 'second', 'user', 'bob', 3);
         INSERT INTO commit_closures(sha, number, landed_by)
             VALUES ('0123456789abcdef0123456789abcdef01234567', 7, 'bob');",
    ).expect("existing thread");

    let runtime = ExtensionRuntime::new().expect("runtime");
    let component = runtime.compile(&package.component).expect("compile");
    let mut replies = Vec::new();
    for _ in 0..2 {
        // Reinstalling after the first reservation must keep the same transfer.
        apply_migrations(sql.as_ref(), &package.migrations)
            .await
            .expect("upgrade");
        let reply = component
            .call_tool(
                env(&sql, CallLimits::default()),
                "reserve-move",
                r#"{"number":7,"destination":"project web","targetId":"web-installation"}"#,
                &context(),
            )
            .await
            .expect("call");
        replies
            .push(serde_json::from_str::<Value>(&reply.result.expect("reserved")).expect("json"));
    }
    // The old commit must stay spent after a move upgrade and reinstall.
    let pusher: String = sql
        .0
        .lock()
        .expect("database")
        .query_row(
            "SELECT landed_by FROM commit_closures WHERE number = 7 AND sha = ?1",
            ["0123456789abcdef0123456789abcdef01234567"],
            |row| row.get(0),
        )
        .expect("record of earlier closure");
    assert_eq!(pusher, "bob");
    assert_eq!(replies[0], replies[1]);
    let transfer = &replies[0];
    assert!(
        transfer["transferId"]
            .as_str()
            .is_some_and(|s| !s.is_empty())
    );
    assert_eq!(transfer["version"], 8);
    let item = &transfer["issue"];
    assert_eq!(item["title"], "Before upgrade");
    let comments = item["comments"].as_array().expect("comments");
    assert_eq!(comments.len(), 2);
    assert_eq!(comments[0]["body"], "first");
    assert_eq!(comments[1]["body"], "second");
}

#[tokio::test]
#[ignore = "needs TARTAN_ISSUES_PACKAGE; run scripts/e2e.sh"]
async fn a_call_out_of_fuel_fails_without_effects() {
    let package = package();
    let runtime = ExtensionRuntime::new().expect("runtime");
    let component = runtime.compile(&package.component).expect("compile");
    let sql = MemorySql::new();
    apply_migrations(sql.as_ref(), &package.migrations)
        .await
        .expect("migrations");
    let starved = CallLimits {
        fuel: 1_000,
        ..CallLimits::default()
    };
    let result = component
        .call_tool(env(&sql, starved), "list", "{}", &context())
        .await;
    assert!(result.is_err(), "a call without fuel traps");
}

#[test]
fn a_component_outside_the_world_is_refused() {
    let runtime = ExtensionRuntime::new().expect("runtime");
    assert!(runtime.compile(b"not wasm").is_err());
}

fn project(sql: &Arc<MemorySql>, name: Option<&str>) -> CallEnvironment {
    let mut environment = env(sql, CallLimits::default());
    environment.installation = json!({"repositoryPath":"acme/shop","project":{
        "name":"web","root":"apps/web","issuePrefix":name,"issueAliases":["WEB","SITE"]
    }})
    .to_string();
    environment
}

async fn issue_tool(
    component: &tartan_extensions::ExtensionComponent,
    environment: CallEnvironment,
    name: &str,
    args: Value,
) -> Value {
    let outcome = component
        .call_tool(environment, name, &args.to_string(), &context())
        .await
        .expect("call");
    serde_json::from_str(&outcome.result.expect("success")).expect("json")
}

#[tokio::test]
#[ignore = "needs TARTAN_ISSUES_PACKAGE; run scripts/e2e.sh"]
async fn project_keys_are_derived_and_search_preserves_titles_filters_and_numbers() {
    let package = package();
    let component = ExtensionRuntime::new()
        .expect("runtime")
        .compile(&package.component)
        .expect("compile");
    let sql = MemorySql::new();
    apply_migrations(sql.as_ref(), &package.migrations)
        .await
        .expect("migrate");
    let first = issue_tool(
        &component,
        env(&sql, CallLimits::default()),
        "create",
        json!({"title":"Retry uploads"}),
    )
    .await;
    assert_eq!(first["issue"]["key"], "#1");
    let second = issue_tool(
        &component,
        project(&sql, Some("WEB")),
        "create",
        json!({"title":"Related to WEB-1"}),
    )
    .await;
    assert_eq!(second["issue"]["key"], "WEB-2");
    for args in [
        json!({"number":1}),
        json!({"key":" web-1 "}),
        json!({"key":"#1"}),
        json!({"key":"SITE-1"}),
    ] {
        let got = issue_tool(&component, project(&sql, Some("SITE")), "get", args).await;
        assert_eq!(got["issue"]["key"], "SITE-1");
        assert_eq!(got["issue"]["number"], 1);
        assert_eq!(got["issue"]["version"], first["issue"]["version"]);
    }
    for args in [
        json!({"key":"other/repo#WEB-1"}),
        json!({"key":"WEB-01"}),
        json!({"key":"WEB-1","number":1}),
        json!({"key":"OTHER-1"}),
        json!({}),
    ] {
        let got = component
            .call_tool(
                project(&sql, Some("SITE")),
                "get",
                &args.to_string(),
                &context(),
            )
            .await
            .expect("call");
        assert!(got.result.is_err());
        assert!(got.effects.is_empty());
    }
    let found = issue_tool(
        &component,
        project(&sql, Some("SITE")),
        "list",
        json!({"q":"web-1"}),
    )
    .await;
    assert_eq!(found["issues"].as_array().expect("results").len(), 2);
    let found = issue_tool(
        &component,
        project(&sql, None),
        "list",
        json!({"q":"WEB-1","before":2}),
    )
    .await;
    assert_eq!(found["issues"][0]["key"], "#1");
    let closed = issue_tool(
        &component,
        project(&sql, Some("SITE")),
        "close",
        json!({"number":1}),
    )
    .await;
    assert_eq!(closed["issue"]["key"], "SITE-1");
    let found = issue_tool(
        &component,
        project(&sql, Some("SITE")),
        "list",
        json!({"q":"web-1","state":"closed"}),
    )
    .await;
    assert_eq!(found["issues"].as_array().expect("results").len(), 1);
    assert_eq!(found["issues"][0]["number"], 1);
    let exported = issue_tool(
        &component,
        project(&sql, Some("SITE")),
        "export",
        json!({"number":1}),
    )
    .await;
    assert!(exported["issue"].get("key").is_none());
    sql.exec_script("UPDATE issues SET number = 2147483647 WHERE number = 2")
        .await
        .expect("limit");
    let refused = component
        .call_tool(
            project(&sql, None),
            "create",
            r#"{"title":"overflow"}"#,
            &context(),
        )
        .await
        .expect("call");
    assert!(refused.result.is_err());
    assert!(refused.effects.is_empty());
}

fn landed(sha: &str, numbers: std::ops::RangeInclusive<u32>) -> tartan_extensions::Event {
    tartan_extensions::Event {
        id: "push".into(),
        seq: 1,
        kind: "issues.close".into(),
        source: "repo:r".into(),
        node: "r".into(),
        repo: Some("r".into()),
        subject: None,
        actor: Actor {
            kind: ActorKind::User,
            id: "acct_lander".into(),
            on_behalf_of: None,
        },
        caused_by: None,
        correlation: None,
        time_ms: 1,
        depth: 0,
        shadow: false,
        data: json!({"targets":numbers.map(|n|(sha,n)).collect::<Vec<_>>()}).to_string(),
    }
}

#[tokio::test]
#[ignore = "needs TARTAN_ISSUES_PACKAGE; run scripts/e2e.sh"]
async fn interrupted_batch_replays_once_and_rebase_has_a_new_identity() {
    let package = package();
    let component = ExtensionRuntime::new()
        .expect("runtime")
        .compile(&package.component)
        .expect("compile");
    let sql = MemorySql::new();
    apply_migrations(sql.as_ref(), &package.migrations)
        .await
        .expect("migrate");
    sql.exec_script(
        "WITH RECURSIVE nums(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM nums WHERE n<257)
        INSERT INTO issues (number,title,author_kind,author_id,created_at,updated_at)
        SELECT n,'Open me','user','acct_author',1,1 FROM nums;",
    )
    .await
    .expect("257 issues");
    let sha = "a".repeat(40);
    let limits = package
        .manifest
        .limits_for(tartan_extensions::CallEntry::Event);
    let mut invalid = landed(&sha, 1..=1);
    invalid.actor.kind = ActorKind::System;
    assert!(
        component
            .on_event(env(&sql, limits), &invalid)
            .await
            .expect("call")
            .result
            .is_err()
    );
    for start in (1..=257).step_by(50) {
        let event = landed(&sha, start..=(start + 49).min(257));
        let batch = component
            .on_event(env(&sql, limits), &event)
            .await
            .expect("close");
        batch.result.expect("batch committed");
        assert!(!batch.effects.is_empty() && batch.effects.len() <= 256);
        // The reader crashed before acknowledging the commit, then resumed.
        let retry = component
            .on_event(env(&sql, limits), &event)
            .await
            .expect("retry");
        retry.result.expect("batch replayed");
        assert!(retry.effects.is_empty());
    }
    let counts = issue_tool(&component, project(&sql, None), "list", json!({})).await;
    assert_eq!(counts["closed"], 257);
    let got = issue_tool(&component, project(&sql, None), "get", json!({"number":1})).await;
    assert_eq!(got["comments"][0]["author"]["id"], "acct_lander");
    assert!(
        got["comments"][0]["body"]
            .as_str()
            .expect("comment")
            .contains(&sha)
    );
    issue_tool(
        &component,
        project(&sql, None),
        "reopen",
        json!({"number":1}),
    )
    .await;
    for (commit, expected) in [(sha, "open"), ("b".repeat(40), "closed")] {
        component
            .on_event(env(&sql, limits), &landed(&commit, 1..=1))
            .await
            .expect("call")
            .result
            .expect("handled");
        let found = issue_tool(
            &component,
            project(&sql, Some("SITE")),
            "get",
            json!({"key":"WEB-1"}),
        )
        .await;
        assert_eq!(found["issue"]["state"], expected);
    }
}
