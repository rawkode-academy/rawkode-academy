//! GitHub's JSON API is a fixture. The clone, comparison, update, indexing and issue tools
//! all run through the actual forge using two repositories in the same test deployment.

use std::path::Path;
use std::time::{Duration, Instant};

use axum::{Json, Router, routing::get};
use reqwest::Client;
use serde_json::{Value, json};

use super::{DEADLINE, api, common, run, token};

const JOBS: &str = "/-/api/imports";
const PREVIEW: &str = "/-/api/imports/preview";
const PROJECTS: &str = "/-/api/tree/acme/refresh/-/projects";
const CONFIG: &str = r#"package tartan

import "tartan.rawkode.academy/issues"

extensions: "issues.tartan.rawkode.academy": issues.#Extension
projects: extensions: "issues.tartan.rawkode.academy": issues.#Extension
"#;

pub(super) fn github(router: Router, base: &str) -> Router {
    let url = format!("{base}/acme/upstream.git");
    router
        .route(
            "/repos/acme/upstream",
            get(move || async move {
                Json(json!({
                    "full_name": "acme/upstream", "clone_url": url,
                    "default_branch": "main", "has_issues": true,
                }))
            }),
        )
        .route(
            "/repos/acme/upstream/labels",
            get(|| async { Json(json!([])) }),
        )
        .route(
            "/repos/acme/upstream/issues/{number}",
            get(|axum::extract::Path(n): axum::extract::Path<u32>| async move {
                let mut issue = json!({
                    "number":n, "title":format!("Issue {n}"),"comments":0,"state":"open",
                    "created_at":"2026-06-08T00:00:00Z","user":{"login":"alice"}
                });
                match n {
                    9 => issue["pull_request"] = json!({}),
                    10 => issue["number"] = json!(999),
                    11 => issue["comments"] = json!(1),
                    12 => issue["url"] = json!("https://api.github.com/repos/other/repo/issues/12"),
                    _ => return Err(axum::http::StatusCode::NOT_FOUND),
                }
                Ok(Json(issue))
            }),
        )
        .route(
            "/repos/acme/upstream/issues/11/comments",
            get(|| async {Json(json!([{"body":"Only on Website","user":{"login":"bob"},"created_at":"2026-06-09T00:00:00Z"}]))}),
        )
        .route(
            "/repos/acme/upstream/issues",
            get(|| async {
                Json(json!([{
                    "number": 7, "title": "Document the API", "comments": 0, "state": "open",
                    "created_at": "2026-06-08T00:00:00Z", "user": {"login":"alice"}
                }]))
            }),
        )
}

async fn read(http: &Client, base: &str, path: &str) -> Value {
    http.get(format!("{base}{path}"))
        .bearer_auth(token())
        .send()
        .await
        .expect("gateway answers")
        .error_for_status()
        .expect("success")
        .json()
        .await
        .expect("json")
}

async fn import(http: &Client, base: &str, body: Value) -> Value {
    let job = completed_job(http, base, body).await;
    assert_eq!(job["state"], "done", "{job}");
    job
}

async fn completed_job(http: &Client, base: &str, body: Value) -> Value {
    let job = api(http, base, JOBS, body).await;
    let path = format!("{JOBS}/{}", job["id"].as_str().expect("job id"));
    let start = Instant::now();
    loop {
        let job = read(http, base, &path).await;
        if job["state"] != "running" {
            return job;
        }
        assert!(start.elapsed() < DEADLINE, "job timed out: {job}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

pub(super) async fn refresh(http: &Client, base: &str, dir: &Path) {
    let repo = dir.join("github");
    std::fs::create_dir(&repo).expect("create GitHub fixture");
    let auth = format!("http.extraHeader=Authorization: Bearer {}", token());
    run(&repo, "git", &["init", "--quiet", "-b", "main"]).await;
    std::fs::write(repo.join("README.md"), "initial\n").expect("write initial commit");
    run(&repo, "git", &["add", "."]).await;
    run(&repo, "git", &["commit", "--quiet", "-m", "initial"]).await;
    let from = run(&repo, "git", &["rev-parse", "HEAD"]).await;
    for slug in ["refresh", "upstream"] {
        let created = api(
            http,
            base,
            "/-/api/tree/acme",
            json!({"kind":"repo", "slug":slug}),
        )
        .await;
        let url = created["clone_url"].as_str().expect("clone URL");
        run(&repo, "git", &["-c", &auth, "push", "--quiet", url, "main"]).await;
        if slug == "refresh" {
            std::fs::create_dir(repo.join("cue.mod")).expect("create module");
            std::fs::write(repo.join("cue.mod/module.cue"), common::repository_module())
                .expect("write module");
            std::fs::write(repo.join("tartan.cue"), CONFIG).expect("write Tartan configuration");
            for (name, display) in [("web", "Website"), ("api", "API")] {
                let path = repo.join("apps").join(name);
                std::fs::create_dir_all(&path).expect("create project");
                std::fs::write(path.join("env.cue"), format!(
                    "package cuenv\nname: \"{name}\"\ngroup: \"Academy\"\ndisplayName: \"{display}\"\n"
                )).expect("write cuenv package");
            }
            run(&repo, "git", &["add", "."]).await;
            run(&repo, "git", &["commit", "--quiet", "-m", "add projects"]).await;
        }
    }
    let to = run(&repo, "git", &["rev-parse", "HEAD"]).await;
    let body = json!({"repository":"acme/upstream", "into":"acme", "slug":"refresh", "code":true, "issues":false});
    let denied = http
        .post(format!("{base}{PREVIEW}"))
        .json(&body)
        .send()
        .await
        .expect("gateway answers");
    assert!(matches!(denied.status().as_u16(), 401 | 403));
    let preview = api(http, base, PREVIEW, body.clone()).await;
    assert_eq!(preview["from"], from);
    assert_eq!(preview["to"], to);
    assert_eq!(preview["path"], "acme/refresh");
    assert_eq!(read(http, base, JOBS).await["imports"], json!([]));
    assert_eq!(read(http, base, PROJECTS).await, json!([]));
    let mut invalid = body.clone();
    invalid["project"] = json!("web");
    let refused = http
        .post(format!("{base}{PREVIEW}"))
        .bearer_auth(token())
        .json(&invalid)
        .send()
        .await
        .expect("gateway answers");
    assert_eq!(refused.status().as_u16(), 400);
    let mut confirm = body.clone();
    confirm["refresh"] = preview.clone();
    confirm["refresh"]["repo_id"] = json!("different");
    let refused = http
        .post(format!("{base}{JOBS}"))
        .bearer_auth(token())
        .json(&confirm)
        .send()
        .await
        .expect("gateway answers");
    assert_eq!(refused.status().as_u16(), 409);
    confirm["refresh"] = preview;
    import(http, base, confirm).await;
    let current = api(http, base, PREVIEW, body).await;
    assert_eq!(current["from"], to);
    assert_eq!(current["to"], to);

    let start = Instant::now();
    loop {
        let projects = read(http, base, PROJECTS).await;
        if projects[1]["installations"][0]["extension_id"] == "issues.tartan.rawkode.academy" {
            assert_eq!(projects[1]["name"], "web");
            assert_eq!(projects[1]["group"], "Academy");
            assert_eq!(projects[1]["displayName"], "Website");
            break;
        }
        assert!(
            start.elapsed() < DEADLINE,
            "configuration did not apply: {projects}"
        );
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    let mut issues = json!({"repository":"acme/upstream", "into":"acme", "slug":"refresh",
        "code":false, "issues":true, "project":"unknown"});
    let refused = http
        .post(format!("{base}{JOBS}"))
        .bearer_auth(token())
        .json(&issues)
        .send()
        .await
        .expect("gateway answers");
    assert_eq!(refused.status().as_u16(), 404);
    for (scope, message) in [
        ("web", "Imported 1 issue"),
        ("web", "1 already there"),
        ("api", "Imported 1 issue"),
    ] {
        issues["project"] = json!(scope);
        let job = import(http, base, issues.clone()).await;
        assert_eq!(job["project"], scope);
        assert!(
            job["steps"][1]["detail"]
                .as_str()
                .expect("issue progress")
                .contains(message),
            "{job}"
        );
    }
    // Only the explicit issue endpoint returns #11. A missing issue, transfer
    // or PR following it must fail before any writes, without listing the backlog.
    issues["project"] = json!("web");
    for (n, problem) in [
        (9, "pull request"),
        (10, "no longer matches"),
        (12, "no longer matches"),
        (13, "Cannot read"),
    ] {
        issues["issue_numbers"] = json!([11, n]);
        let job = completed_job(http, base, issues.clone()).await;
        assert_eq!(job["state"], "failed", "{job}");
        assert!(
            job["error"].as_str().expect("reason").contains(problem),
            "{job}"
        );
    }
    issues["issue_numbers"] = json!([7, 11]);
    for expected in [
        "Imported 1 issue; 1 already there",
        "Imported 0 issues; 2 already there",
    ] {
        let job = import(http, base, issues.clone()).await;
        assert_eq!(job["issue_numbers"], json!([7, 11]));
        assert_eq!(job["steps"][1]["detail"], expected, "{job}");
    }
    let detail = api(http,base,"/-/api/tree/acme/refresh/-/projects/web/extensions/issues.tartan.rawkode.academy/tools/get",json!({"number":11})).await;
    assert!(detail.to_string().contains("Only on Website"), "{detail}");
    for (scope, count) in [("", 0), ("projects/web/", 2), ("projects/api/", 1)] {
        let path = format!(
            "/-/api/tree/acme/refresh/-/{scope}extensions/issues.tartan.rawkode.academy/tools/list"
        );
        let list = api(http, base, &path, json!({})).await;
        assert_eq!(
            list["issues"].as_array().expect("issues").len(),
            count,
            "{list}"
        );
        if count == 1 {
            assert_eq!(list["issues"][0]["number"], 7);
        }
    }
}
