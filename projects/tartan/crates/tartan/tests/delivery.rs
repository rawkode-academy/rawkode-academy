//! End-to-end workflow from a real Issues snapshot to a claim, review and deployment.
//! The test uses actual extension components, subscriptions, SQLite and gateway policies.

mod common;

use common::{Forge, PLAIN_MODULE, package};
use serde_json::{Value, json};

const BASE: &str = "/-/api/tree/acme/app/-";
const CONFIG: &str = r#"package tartan
extensions: "issues.tartan.rawkode.academy": version: "0.11.0"
extensions: "delivery.tartan.rawkode.academy": version: "0.1.0"
extensions: "reviews.tartan.rawkode.academy": version: "0.1.0"
"#;

fn route(extension: &str, kind: &str, operation: &str) -> String {
    format!("{BASE}/extensions/{extension}.tartan.rawkode.academy/{kind}/{operation}")
}

fn tool(extension: &str, operation: &str) -> String {
    route(extension, "tools", operation)
}

async fn rendered(forge: &Forge, extension: &str, name: &str, body: Value) -> String {
    let doc = forge.ok(&route(extension, "render", name), body).await;
    assert_eq!(doc["v"], 2, "{doc}");
    doc.to_string()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs the first-party modules, CUE registries and Rivet engine; run scripts/e2e.sh"]
async fn planning_review_and_release_follow_their_sources() {
    let forge = Forge::start("delivery-test").await;
    for variable in ["TARTAN_REVIEWS_PACKAGE", "TARTAN_DELIVERY_PACKAGE"] {
        let package = package(variable);
        forge
            .modules
            .publish(&package, &package.manifest.raw, None)
            .await;
    }
    let report = forge.sync_extension_modules().await;
    assert_eq!(report.registered.len(), 4, "{report:?}");
    forge
        .ok("/-/api/tree", json!({"kind":"group","slug":"acme"}))
        .await;
    forge
        .ok("/-/api/tree/acme", json!({"kind":"repo","slug":"app"}))
        .await;
    let sha = forge.push_config("acme/app", Some(CONFIG)).await;
    forge
        .until_installed(
            "acme/app",
            &[
                "delivery.tartan.rawkode.academy@0.1.0",
                "issues.tartan.rawkode.academy@0.11.0",
                "reviews.tartan.rawkode.academy@0.1.0",
            ],
        )
        .await;

    let (status, visible) = forge.get(&format!("{BASE}/contributions")).await;
    assert_eq!(status, 200, "{visible}");
    assert!(visible.to_string().contains("change-reviews"), "{visible}");
    // The subscription must include the push which enabled Reviews.
    forge
        .until(
            "main tip",
            async || {
                forge
                    .post(&tool("reviews", "branches"), json!({"sha":sha}))
                    .await
                    .1
            },
            |v| v["branches"] == json!(["refs/heads/main"]),
        )
        .await;
    let issue = forge
        .ok(
            &tool("issues", "create"),
            json!({"title":"Ship Academy site"}),
        )
        .await;
    assert_eq!(issue["issue"]["number"], 1);
    let get = async || {
        forge
            .post(&tool("delivery", "get"), json!({"number":1}))
            .await
            .1
    };
    forge
        .until("issue projection", get, |v| v["work"]["version"] == 1)
        .await;
    let plan = json!({"number":1,"version":1,"priority":"urgent","milestone":"Launch","blocker":"Missing icons"});
    forge
        .ok(
            &route("delivery", "actions", "plan"),
            json!({"payload":plan}),
        )
        .await;
    let counts = forge.ok(&tool("delivery", "summary"), json!({})).await;
    assert_eq!(counts["blocked"], 1, "{counts}");
    let list = forge
        .ok(&tool("delivery", "list"), json!({"milestone":"Launch"}))
        .await;
    assert_eq!(list["work"][0]["priority"], "urgent", "{list}");
    let claim = json!({"number":1,"version":2});
    let claimed = forge.ok(&tool("delivery", "claim"), claim.clone()).await;
    assert!(
        claimed["work"]["owner"]["agent"]
            .as_str()
            .is_some_and(|a| a.starts_with("token:"))
    );
    let (status, _) = forge.post(&tool("delivery", "claim"), claim).await;
    assert_eq!(status, 409);
    let queue = rendered(&forge, "delivery", "delivery", json!({})).await;
    assert!(queue.contains("Ship Academy site"), "{queue}");
    let panel = rendered(
        &forge,
        "delivery",
        "issue-delivery",
        json!({"entity":{"kind":"issue","id":"1"}}),
    )
    .await;
    assert!(panel.contains("Missing icons"), "{panel}");

    let change = json!({"ref":sha,"entity":{"kind":"change","id":sha}});
    let panel = rendered(&forge, "reviews", "change-reviews", change).await;
    assert!(panel.contains("Request review"), "{panel}");
    let request =
        json!({"title":"Check the navigation","ref_name":"refs/heads/main","sha":sha,"issue":1});
    let result = forge.ok(&tool("reviews", "request"), request.clone()).await;
    let id = result["review"]["id"].as_str().expect("review id");
    let (status, _) = forge.post(&tool("reviews", "request"), request).await;
    assert_eq!(status, 409);
    let (status, _) = forge
        .post(
            &tool("reviews", "decide"),
            json!({"id":id,"version":1,"decision":"approve"}),
        )
        .await;
    assert_eq!(status, 403, "another account must approve");
    forge
        .ok(
            &tool("reviews", "comment"),
            json!({"id":id,"version":1,"body":"Check mobile too"}),
        )
        .await;
    let detail = rendered(&forge, "reviews", "review", json!({"route":id})).await;
    assert!(detail.contains("Check mobile too"), "{detail}");
    forge
        .until("linked review", get, |v| v["reviews"][0]["version"] == 2)
        .await;
    let detail = rendered(&forge, "delivery", "detail", json!({"route":"issue/1"})).await;
    assert!(detail.contains("Check the navigation"), "{detail}");

    let run = json!({"number":1,"version":3,"stage":"production","outcome":"success",
        "sha":sha,"url":"https://ci.example/runs/12"});
    let recorded = forge.ok(&tool("delivery", "report"), run.clone()).await;
    assert_eq!(recorded["changed"], true);
    let retry = forge.ok(&tool("delivery", "report"), run).await;
    assert_eq!(retry["changed"], false);
    let released = forge
        .ok(&tool("delivery", "list"), json!({"filter":"shipped"}))
        .await;
    assert_eq!(released["work"][0]["production"]["sha"], sha);

    forge.push_config("acme/app", Some(CONFIG)).await;
    let updated = forge
        .until("review superseded by push", get, |v| {
            v["reviews"][0]["state"] == "superseded"
        })
        .await;
    assert_eq!(
        updated["work"]["production"]["sha"], sha,
        "release evidence stays on the original commit"
    );
    let log = forge
        .get(&format!(
            "{BASE}/extensions/delivery.tartan.rawkode.academy/events"
        ))
        .await
        .1;
    assert_eq!(log["events"].as_array().map(Vec::len), Some(3), "{log}");
    assert_eq!(
        log["events"][2]["type"],
        "x.delivery.tartan.rawkode.academy.run.reported"
    );
    // Pilot configuration: the same extensions on a repository and one project.
    // Branch events belong to both, issue and review snapshots to their own scope.
    let project_sha = forge
        .push_files(
            "acme/app",
            &[
                ("cue.mod/module.cue", PLAIN_MODULE),
                ("tartan.cue", CONFIG),
                (
                    "projects/web/env.cue",
                    "package cuenv\nname: \"web\"\ndisplayName: \"Website\"\ngroup: \"Academy\"\n",
                ),
                ("projects/web/tartan.cue", CONFIG),
            ],
        )
        .await;
    let scoped = |path: &str| path.replacen("/-/extensions/", "/-/projects/web/extensions/", 1);
    let heads = scoped(&tool("reviews", "heads"));
    let branch = forge
        .until(
            "project head",
            async || forge.post(&heads, json!({})).await.1,
            |v| v["heads"][0]["sha"] == project_sha,
        )
        .await;
    let seq = &branch["heads"][0]["seq"];
    let view = scoped(&route("reviews", "render", "review"));
    let selected = forge.ok(&view, json!({"route":format!("tip/{seq}")})).await;
    assert!(
        selected.to_string().contains("Request review"),
        "{selected}"
    );
    let project_issue = forge
        .ok(
            &scoped(&tool("issues", "create")),
            json!({"title":"Independent project work"}),
        )
        .await;
    assert_eq!(project_issue["issue"]["number"], 1, "{project_issue}");
    let reviewed = forge.ok(&scoped(&tool("reviews","request")),
        json!({"title":"Only for Website","sha":project_sha,"ref_name":"refs/heads/main","issue":1})).await;
    let project_get = scoped(&tool("delivery", "get"));
    let project_work = forge
        .until(
            "project review",
            async || forge.post(&project_get, json!({"number":1})).await.1,
            |v| v["reviews"][0]["id"] == reviewed["review"]["id"],
        )
        .await;
    assert_eq!(project_work["work"]["title"], "Independent project work");
    assert!(project_work["work"]["production"].is_null());
    let doc = forge
        .ok(
            &scoped(&route("delivery", "render", "detail")),
            json!({"route":"issue/1"}),
        )
        .await
        .to_string();
    assert!(
        doc.contains("/acme/app/-/p/web/x/reviews.tartan.rawkode.academy/"),
        "{doc}"
    );
    let original = get().await;
    assert_eq!(
        original["reviews"].as_array().map(Vec::len),
        Some(1),
        "{original}"
    );
    assert_eq!(original["reviews"][0]["id"], id);
    assert_eq!(original["work"]["production"]["sha"], sha);
    forge.stop().await;
}
