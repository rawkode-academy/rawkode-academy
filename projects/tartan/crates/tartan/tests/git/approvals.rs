//! Files that only change with an approval, through the real stack: who can give it, what lands
//! with it, and that no push goes around it.

use std::path::Path;
use std::time::Instant;

use reqwest::Client;
use serde_json::{Value, json};
use tartan::SyncReport;

use super::contributors::Person;
use super::pulls::World;
use super::{DEADLINE, api, common};

const PULLS: &str = "pulls.tartan.rawkode.academy";
const REVIEWS: &str = "reviews.tartan.rawkode.academy";
const REPO: &str = "/-/api/tree/acme/specs/-";
/// Carol lands everything, and Bob approves without landing.
const CONFIG: &str = r#"package tartan
extensions: "pulls.tartan.rawkode.academy": {
	version: "0.5.2"
	settings: protected: ["main"]
}
access: users: {
	bob: permissions: ["branches.push", "pulls.open", "reviews.approve"]
	carol: permissions: ["branches.push", "pulls.*"]
}
"#;
const RULE: &str = r#"package tartan
extensions: "reviews.tartan.rawkode.academy": {
	version: "0.2.1"
	settings: approvals: [{
		paths: ["**/openspec/changes/**", "approvals.cue"]
		except: ["**/openspec/changes/*/tasks.md"]
	}]
}
"#;

/// Sessions of the repository's owner and of two people it lets in, in a browser and with `tt`.
pub(super) struct Sessions {
    pub alice: String,
    pub alice_browser: String,
    pub bob_browser: String,
    pub carol: String,
    pub carol_browser: String,
}

async fn reviews(person: &Person<'_>, name: &str, body: Value) -> (u16, Value) {
    let path = format!("{REPO}/extensions/{REVIEWS}/tools/{name}");
    person.send(reqwest::Method::POST, &path, Some(body)).await
}

async fn approve(person: &Person<'_>, number: u64, sha: &str) -> (u16, Value) {
    let body = json!({"pull": number, "sha": sha, "decision": "approve"});
    reviews(person, "decide", body).await
}

/// Waits until the review of a pull request is as `found` wants it.
async fn reviewed(person: &Person<'_>, number: u64, found: impl Fn(&Value) -> bool) -> Value {
    let start = Instant::now();
    loop {
        let (_, read) = reviews(person, "get", json!({"pull": number})).await;
        if found(&read) {
            return read;
        }
        assert!(start.elapsed() < DEADLINE, "never reviewed: {read}");
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
}

pub(super) async fn approvals(
    http: &Client,
    base: &str,
    dir: &Path,
    owner_token: &str,
    sessions: Sessions,
    sync: impl AsyncFn(&common::ModuleSource) -> SyncReport,
) {
    let modules = common::ModuleSource::default();
    modules.add_extension_modules();
    for name in [
        "TARTAN_PULLS_PACKAGE",
        "TARTAN_REVIEWS_PACKAGE",
        "TARTAN_OPENSPEC_PACKAGE",
    ] {
        let package = common::package(name);
        modules.publish(&package, &package.manifest.raw, None).await;
    }
    sync(&modules).await;

    let work = dir.join("specs");
    std::fs::create_dir_all(work.join("cue.mod")).expect("create work directory");
    let created = api(
        http,
        base,
        "/-/api/tree/acme",
        json!({"kind": "repo", "slug": "specs"}),
    )
    .await;
    let url = created["clone_url"].as_str().expect("clone URL").to_owned();
    let person = |session| Person {
        http,
        base,
        repo: "acme/specs",
        url: &url,
        work: &work,
        session,
        browser: false,
    };
    let browser = |session| Person {
        browser: true,
        ..person(session)
    };
    let owner = person(&sessions.alice);
    let owner_browser = browser(&sessions.alice_browser);
    let token = person(owner_token);
    let bob = browser(&sessions.bob_browser);
    let carol = person(&sessions.carol);
    let carol_browser = browser(&sessions.carol_browser);
    let world = World {
        extension: PULLS,
        repo: REPO,
        http,
        base,
        work: &work,
        url: url.clone(),
        auth: format!("http.extraHeader=Authorization: Bearer {owner_token}"),
    };

    world.git(&["init", "--quiet", "-b", "main"]).await;
    std::fs::write(work.join("cue.mod/module.cue"), common::PLAIN_MODULE).expect("write module");
    std::fs::write(work.join("approvals.cue"), RULE).expect("write the rule");
    // Only the repository has Pulls. The project must reach it through
    // the authorized read fallback, even when the outer client can write.
    std::fs::create_dir_all(work.join("web")).expect("project");
    std::fs::write(work.join("web/env.cue"), "package cuenv\nname: \"web\"\n").expect("project");
    std::fs::write(
        work.join("web/tartan.cue"),
        r#"package tartan
extensions: "openspec.tartan.rawkode.academy": version: "0.4.0"
"#,
    )
    .expect("OpenSpec");
    let first = world.commit("tartan.cue", CONFIG, "configure").await;
    // The first commit has nothing it could need an approval against.
    world.push("main").await;
    world.installed().await;
    World {
        extension: REVIEWS,
        ..world.clone()
    }
    .installed()
    .await;
    let specs = World {
        extension: "openspec.tartan.rawkode.academy",
        repo: "/-/api/tree/acme/specs/-/projects/web",
        ..world.clone()
    };
    specs.installed().await;
    carol.until_holds("pulls.*").await;
    owner.allows_main(&sessions.alice_browser).await;

    let change = work.join("web/openspec/changes/levels");
    std::fs::create_dir_all(&change).expect("the change's directory");
    let propose = async |branch: &str, from: &str, file: &str, text: &str| {
        world
            .git(&["checkout", "--quiet", "-B", branch, from])
            .await;
        std::fs::create_dir_all(&change).expect("the change's directory");
        let sha = world.commit(file, text, branch).await;
        world.push(branch).await;
        let opened = world.tool(
            "open",
            json!({"head": branch, "title": branch, "draft": true}),
        );
        let number = opened.await["pull"]["number"].as_u64().expect("a number");
        (number, sha)
    };

    // An owner's agent proposes a specification. Whoever may approve it is told.
    let proposal = "web/openspec/changes/levels/proposal.md";
    let (number, sha) = propose("spec", &first, proposal, "## Why\n\nLevels.\n").await;
    let compared = specs.tool("review", json!({"number":number})).await;
    assert_eq!(
        compared,
        json!({"title":"spec", "state":"draft", "ref":"spec", "base":first, "head":sha})
    );
    let review = reviewed(&owner, number, |read| read["review"]["sha"] == sha).await;
    assert_eq!(review["review"]["needs"], proposal, "{review}");
    for who in [&owner_browser, &bob] {
        who.is_told(&format!("Approve or send back · #{number} spec"))
            .await;
    }

    // Nobody lands it, whatever they may do otherwise.
    assert_eq!(
        world
            .refused("ready", json!({"number": number}), true)
            .await,
        200
    );
    let merge = json!({"number": number, "expected_head": sha});
    for who in [&carol, &owner, &owner_browser] {
        assert_eq!(who.tool("merge", merge.clone()).await.0, 200);
        let refused = who
            .until(number, "answered", |pull| pull["state"] != "merging")
            .await;
        assert_eq!(refused["state"], "open", "{refused}");
        let message = refused["problem"]["message"].as_str().unwrap_or_default();
        assert!(
            message.contains("needs an approval") && message.contains(&format!("#{number}")),
            "{refused}"
        );
    }
    for refspecs in [&["spec:main"][..], &["spec:main", "spec:other"]] {
        owner.is_refused(refspecs, "needs an approval").await;
    }
    owner
        .is_refused(&["--force", "spec:main"], "needs an approval")
        .await;
    owner.is_refused(&[":main"], "main").await;

    // Nor is it approved by a program, or by somebody who may not.
    for who in [&owner, &token, &carol, &carol_browser] {
        let (status, answer) = approve(who, number, &sha).await;
        assert_eq!(status, 403, "{answer}");
    }

    // The owner answers, comments and sends it back, and a new version starts again.
    let notes = json!([
        {"kind": "answer", "question": "Which?", "body": "All", "path": proposal, "headings": ["Why"]},
        {"kind": "comment", "body": "Say more", "path": proposal, "headings": ["Why"]},
    ]);
    let back = json!({"pull": number, "sha": sha, "decision": "request_changes", "notes": notes});
    let (status, answer) = reviews(&owner_browser, "decide", back).await;
    assert_eq!(status, 200, "{answer}");
    assert_eq!(answer["review"]["state"], "changes_requested");
    world.git(&["checkout", "--quiet", "spec"]).await;
    let old = sha;
    let sha = world
        .commit(proposal, "## Why\n\nMany levels.\n", "say more")
        .await;
    world.push("spec").await;
    let read = reviewed(&owner, number, |read| {
        read["review"]["sha"] == sha && read["review"]["state"] == "pending"
    })
    .await;
    let said = read["history"].as_array().and_then(|entries| {
        entries
            .iter()
            .find(|entry| entry["sha"] == old && entry["notes"].is_array())
    });
    assert_eq!(said.map(|entry| &entry["notes"]), Some(&notes), "{read}");
    assert_eq!(approve(&owner_browser, number, &old).await.0, 409);

    // Two changes that need nobody: one from before the specification lands, and its tasks.
    let (plain, plain_sha) = propose("plain", &first, "a.txt", "a\n").await;

    // One press in the browser approves it and lands it.
    let (status, answer) = approve(&owner_browser, number, &sha).await;
    assert_eq!(status, 200, "{answer}");
    assert_eq!(answer["review"]["not_landed"], Value::Null, "{answer}");
    let merged = owner
        .until(number, "landed", |pull| pull["state"] == "merged")
        .await;
    let compared = specs.tool("review", json!({"number":number})).await;
    assert_eq!(compared["state"], "merged");
    assert_eq!(compared["head"], merged["merged_sha"]);

    // What is behind it takes nothing out, so it lands without an approval.
    assert_eq!(carol.tool("ready", json!({"number": plain})).await.0, 200);
    let merge = json!({"number": plain, "expected_head": plain_sha});
    assert_eq!(carol.tool("merge", merge).await.0, 200);
    let landed = carol
        .until(plain, "answered", |pull| {
            pull["state"] != "merging" && pull["state"] != "open" || pull["problem"].is_object()
        })
        .await;
    assert_eq!(landed["state"], "merged", "{landed}");

    // A push to main is fine as long as it leaves the covered files alone.
    let main = async || {
        world
            .git(&["-c", &world.auth, "fetch", "--quiet", &url, "main"])
            .await;
        world.git(&["rev-parse", "FETCH_HEAD"]).await
    };
    world
        .git(&["checkout", "--quiet", "-B", "main", &main().await])
        .await;
    let tasks = "web/openspec/changes/levels/tasks.md";
    world.commit(tasks, "- [ ] 1.1 Start\n", "tasks").await;
    owner.pushes(&["main"]).await;
    // Going back to before the specification takes it out again.
    owner
        .is_refused(&["--force", &format!("{first}:main")], "needs an approval")
        .await;

    // The rule doesn't go by another name either: not by a push, and not by an owner's agent.
    let start = main().await;
    for (branch, change) in [
        ("renamed", &["mv", "approvals.cue", "other.cue"][..]),
        ("removed", &["rm", "--quiet", "approvals.cue"]),
    ] {
        world
            .git(&["checkout", "--quiet", "-B", branch, &start])
            .await;
        world.git(change).await;
        world.git(&["commit", "--quiet", "-m", branch]).await;
        let sha = world.git(&["rev-parse", "HEAD"]).await;
        let to_main = format!("{branch}:main");
        for refspecs in [&[to_main.as_str()][..], &["--force", &to_main]] {
            owner.is_refused(refspecs, "needs an approval").await;
        }
        world.push(branch).await;
        let opened = world.tool("open", json!({"head": branch, "title": branch}));
        let number = opened.await["pull"]["number"].as_u64().expect("a number");
        let merge = json!({"number": number, "expected_head": sha});
        assert_eq!(token.tool("merge", merge).await.0, 200);
        let refused = token
            .until(number, "answered", |pull| pull["state"] != "merging")
            .await;
        assert_eq!(refused["state"], "open", "{refused}");
        let message = refused["problem"]["message"].as_str().unwrap_or_default();
        assert!(message.contains("needs an approval"), "{refused}");
    }
    assert_eq!(main().await, start);

    // Bob may approve but not land: his approval stays, and Carol lands it.
    let rule = RULE.replace("\"approvals.cue\"", "\"approvals.cue\", \"b.txt\"");
    let (number, sha) = propose("rule", &main().await, "approvals.cue", &rule).await;
    let (status, answer) = approve(&bob, number, &sha).await;
    assert_eq!(status, 200, "{answer}");
    let why = answer["review"]["not_landed"].as_str().unwrap_or_default();
    assert!(why.contains("may not land"), "{answer}");
    assert_eq!(carol.tool("ready", json!({"number": number})).await.0, 200);
    let merge = json!({"number": number, "expected_head": sha});
    assert_eq!(carol.tool("merge", merge).await.0, 200);
    carol
        .until(number, "landed", |pull| pull["state"] == "merged")
        .await;

    let listed = world.git(&["-c", &world.auth, "ls-remote", &url]).await;
    assert!(!listed.contains("refs/incoming/"), "{listed}");
}
