//! Pull requests through the real stack: the extension opens them, follows pushes and has the
//! forge land them on the Git host.

use std::path::Path;
use std::time::Instant;

use reqwest::Client;
use serde_json::{Value, json};
use tartan::SyncReport;

use super::{DEADLINE, api, common, run, token};

const ID: &str = "pulls.tartan.rawkode.academy";
const REPO: &str = "/-/api/tree/acme/proposals/-";
const CONFIG: &str = r#"package tartan
extensions: "pulls.tartan.rawkode.academy": {
	version: "0.3.0"
	settings: protected: ["main"]
}
"#;

struct World<'a> {
    repo: &'static str,
    http: &'a Client,
    base: &'a str,
    work: &'a Path,
    url: String,
    auth: String,
}

impl World<'_> {
    async fn git(&self, args: &[&str]) -> String {
        run(self.work, "git", args).await
    }

    async fn commit(&self, file: &str, text: &str, message: &str) -> String {
        std::fs::write(self.work.join(file), text).expect("write");
        self.git(&["add", "."]).await;
        self.git(&["commit", "--quiet", "-m", message]).await;
        self.git(&["rev-parse", "HEAD"]).await
    }

    async fn push(&self, refspec: &str) {
        self.git(&["-c", &self.auth, "push", "--quiet", &self.url, refspec])
            .await;
    }

    /// The commit `branch` points at on the Git host, empty when it does not exist.
    async fn tip(&self, branch: &str) -> String {
        let name = format!("refs/heads/{branch}");
        let listed = self
            .git(&["-c", &self.auth, "ls-remote", &self.url, &name])
            .await;
        listed.split('\t').next().unwrap_or_default().to_owned()
    }

    async fn tool(&self, name: &str, body: Value) -> Value {
        let path = format!("{}/extensions/{ID}/tools/{name}", self.repo);
        api(self.http, self.base, &path, body).await
    }

    /// Waits until the pushed configuration has installed the extension.
    async fn installed(&self) {
        let start = Instant::now();
        loop {
            let listed = self
                .http
                .get(format!("{}{}/extensions", self.base, self.repo))
                .bearer_auth(token())
                .send()
                .await
                .expect("answers")
                .text()
                .await
                .expect("body");
            if listed.contains(ID) {
                return;
            }
            assert!(start.elapsed() < DEADLINE, "never installed: {listed}");
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        }
    }

    async fn refused(&self, name: &str, body: Value, signed_in: bool) -> u16 {
        let mut request = self
            .http
            .post(format!(
                "{}{}/extensions/{ID}/tools/{name}",
                self.base, self.repo
            ))
            .json(&body);
        if signed_in {
            request = request.bearer_auth(token());
        }
        request.send().await.expect("answers").status().as_u16()
    }

    async fn until(&self, number: u64, what: &str, found: impl Fn(&Value) -> bool) -> Value {
        let start = Instant::now();
        loop {
            let read = self.tool("get", json!({"number": number})).await;
            if found(&read["pull"]) {
                return read;
            }
            assert!(start.elapsed() < DEADLINE, "#{number} never {what}: {read}");
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        }
    }
}

/// Drafts that core kept keep their numbers, and catch up with what became of their branches.
async fn takes_over_drafts(
    http: &Client,
    base: &str,
    dir: &Path,
    client: &rivetkit::client::Client,
) {
    let work = dir.join("drafts");
    std::fs::create_dir_all(work.join("cue.mod")).expect("create work directory");
    let created = api(
        http,
        base,
        "/-/api/tree/acme",
        json!({"kind": "repo", "slug": "drafts"}),
    )
    .await;
    let world = World {
        repo: "/-/api/tree/acme/drafts/-",
        http,
        base,
        work: &work,
        url: created["clone_url"].as_str().expect("clone URL").to_owned(),
        auth: format!("http.extraHeader=Authorization: Bearer {}", token()),
    };
    world.git(&["init", "--quiet", "-b", "main"]).await;
    std::fs::write(work.join("cue.mod/module.cue"), common::PLAIN_MODULE).expect("write module");
    let first = world.commit("a.txt", "a\n", "start").await;
    world.push("main").await;
    let repo = tartan_forge::repo_handle(client, created["id"].as_str().expect("id"), None)
        .expect("the repository");
    let mut heads = Vec::new();
    for branch in ["landed", "deleted", "moved"] {
        world
            .git(&["checkout", "--quiet", "-b", branch, &first])
            .await;
        let head = world
            .commit(&format!("{branch}.txt"), "one\n", branch)
            .await;
        world.push(branch).await;
        let draft = tartan_forge::Draft {
            author: "acct_someone".into(),
            title: format!("Add {branch}"),
            body: "Kept by core.".into(),
            base: "main".into(),
            head: branch.into(),
            base_sha: first.clone(),
            head_sha: head.clone(),
        };
        let (number, _, created) = repo
            .send(tartan_forge::OpenDraft(draft))
            .await
            .expect("opened");
        heads.push(head);
        assert_eq!((usize::try_from(number), created), (Ok(heads.len()), true));
    }
    let moved = world.commit("moved.txt", "two\n", "more").await;
    world.push("moved").await;
    world.push(":refs/heads/deleted").await;
    world.git(&["checkout", "--quiet", "landed"]).await;
    world.commit("tartan.cue", CONFIG, "configure").await;
    world.push("landed:main").await;
    world.installed().await;

    // They arrive in order after the installation.
    let start = Instant::now();
    loop {
        let all = world.tool("list", json!({"state": "all"})).await;
        if all["pulls"][0]["number"] == 3 {
            break;
        }
        assert!(start.elapsed() < DEADLINE, "never taken over: {all}");
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
    world
        .until(3, "followed its branch", |p| {
            p["head_sha"] == moved.as_str()
        })
        .await;
    let landed = world.tool("get", json!({"number": 1})).await;
    assert_eq!(landed["pull"]["state"], "merged", "{landed}");
    assert_eq!(landed["pull"]["merged_sha"], heads[0].as_str());
    let deleted = world.tool("get", json!({"number": 2})).await;
    assert_eq!(deleted["pull"]["state"], "closed", "{deleted}");
    let kept = world.tool("get", json!({"number": 3})).await;
    assert_eq!(kept["pull"]["state"], "draft", "{kept}");
    assert_eq!(kept["pull"]["title"], "Add moved");
    assert_eq!(kept["pull"]["body"], "Kept by core.");
    assert_eq!(kept["pull"]["author"]["account"], "acct_someone");
    world.push("moved:refs/heads/next").await;
    let ask = json!({"head": "next", "title": "Next", "draft": true});
    let next = world.tool("open", ask.clone()).await;
    assert_eq!(next["pull"]["number"], 4, "{next}");
    assert_eq!(world.tool("open", ask).await, next, "asking again finds it");
}

pub(super) async fn pulls(
    http: &Client,
    base: &str,
    dir: &Path,
    writer: &str,
    client: &rivetkit::client::Client,
    sync: impl AsyncFn(&common::ModuleSource) -> SyncReport,
) {
    let modules = common::ModuleSource::default();
    modules.add_extension_modules();
    let package = common::package("TARTAN_PULLS_PACKAGE");
    modules.publish(&package, &package.manifest.raw, None).await;
    let report = sync(&modules).await;
    assert!(
        report.registered.contains(&format!("{ID}@0.3.0")),
        "{report:?}"
    );

    takes_over_drafts(http, base, dir, client).await;

    let work = dir.join("proposals");
    std::fs::create_dir_all(work.join("cue.mod")).expect("create work directory");
    let created = api(
        http,
        base,
        "/-/api/tree/acme",
        json!({"kind": "repo", "slug": "proposals"}),
    )
    .await;
    let world = World {
        repo: REPO,
        http,
        base,
        work: &work,
        url: created["clone_url"].as_str().expect("clone URL").to_owned(),
        auth: format!("http.extraHeader=Authorization: Bearer {}", token()),
    };
    world.git(&["init", "--quiet", "-b", "main"]).await;
    std::fs::write(work.join("cue.mod/module.cue"), common::PLAIN_MODULE).expect("write module");
    let first = world.commit("tartan.cue", CONFIG, "configure").await;
    world.push("main").await;
    world.installed().await;

    // A draft follows its branch and cannot land.
    world.git(&["checkout", "--quiet", "-b", "topic"]).await;
    let one = world.commit("a.txt", "a\n", "add a").await;
    world.push("topic").await;
    let opened = world
        .tool(
            "open",
            json!({"head": "topic", "title": "Add letters", "draft": true}),
        )
        .await;
    assert_eq!(opened["pull"]["number"], 1, "{opened}");
    assert_eq!(opened["pull"]["state"], "draft");
    assert_eq!(opened["pull"]["base_sha"], first.as_str());
    assert_eq!(opened["pull"]["head_sha"], one.as_str());
    assert_eq!(
        world.refused("merge", json!({"number": 1}), true).await,
        409
    );
    assert!(matches!(
        world.refused("ready", json!({"number": 1}), false).await,
        401 | 403
    ));
    let two = world.commit("b.txt", "b\n", "add b").await;
    world.push("topic").await;
    world
        .until(1, "followed the push", |p| p["head_sha"] == two.as_str())
        .await;
    world.tool("ready", json!({"number": 1})).await;

    // A second one is stacked on it.
    world.git(&["checkout", "--quiet", "-b", "stacked"]).await;
    world.commit("base.txt", "stacked\n", "add base").await;
    world.push("stacked").await;
    world
        .tool(
            "open",
            json!({"head": "stacked", "base": "topic", "title": "On top"}),
        )
        .await;

    // Only an administrator pushes to main, and what else such a push carries stays out too.
    for refspecs in [
        &["topic:main"][..],
        &["topic:main", "topic:other"],
        &[":main"],
    ] {
        let output = tokio::process::Command::new("git")
            .arg("-c")
            .arg(format!("http.extraHeader=Authorization: Bearer {writer}"))
            .args(["push", &world.url])
            .args(refspecs)
            .current_dir(&work)
            .env("GIT_TERMINAL_PROMPT", "0")
            .output()
            .await
            .expect("run git");
        let said = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{said}");
        assert!(
            said.contains("[remote rejected]") && said.contains("main only takes pull requests"),
            "{said}"
        );
    }
    assert_eq!(world.tip("main").await, first);
    assert_eq!(world.tip("other").await, "");
    // Something large, so that Git sends it in parts after an empty request.
    let noise: String = (0..200_000_u64)
        .map(|n| format!("{:x}", n.wrapping_mul(0x9E37_79B9_7F4A_7C15)))
        .collect();
    world
        .git(&["checkout", "--quiet", "-b", "large", "main"])
        .await;
    let large = world.commit("large.txt", &noise, "large").await;
    run(
        &work,
        "git",
        &[
            "-c",
            &format!("http.extraHeader=Authorization: Bearer {writer}"),
            "push",
            "--quiet",
            &world.url,
            "large",
        ],
    )
    .await;
    assert_eq!(world.tip("large").await, large);

    // Main moves, so landing replays both commits on it. The commit reviewed must be the one
    // that lands.
    world.git(&["checkout", "--quiet", "main"]).await;
    let main = world.commit("base.txt", "main\n", "on main").await;
    world.push("main").await;
    assert_eq!(
        world
            .refused("merge", json!({"number": 1, "expected_head": one}), true)
            .await,
        409
    );
    let landing = world
        .tool("merge", json!({"number": 1, "expected_head": two}))
        .await;
    assert_eq!(landing["pull"]["state"], "merging");
    let landed = world
        .until(1, "landed", |p| {
            p["state"] == "merged" || !p["problem"].is_null()
        })
        .await;
    let tip = world.tip("main").await;
    assert_eq!(landed["pull"]["merged_sha"], tip.as_str(), "{landed}");
    world
        .git(&["-c", &world.auth, "fetch", "--quiet", &world.url, "main"])
        .await;
    assert_eq!(
        world
            .git(&["log", "--format=%s", &format!("{main}..FETCH_HEAD")])
            .await,
        "add b\nadd a"
    );
    assert_eq!(world.tip("topic").await, "", "the landed branch is deleted");

    // The stacked one now targets main, conflicts there, and says so without moving anything.
    world
        .until(2, "was retargeted", |p| p["base"] == "main")
        .await;
    world.tool("merge", json!({"number": 2})).await;
    let failed = world
        .until(2, "answered", |p| p["state"] != "merging")
        .await;
    assert_eq!(failed["pull"]["state"], "open", "{failed}");
    assert_eq!(failed["pull"]["problem"]["code"], "conflict", "{failed}");
    assert_eq!(world.tip("main").await, tip);
    let page = api(
        http,
        base,
        &format!("{REPO}/extensions/{ID}/render/pull"),
        json!({"route": "2"}),
    )
    .await
    .to_string();
    assert!(page.contains("conflicts in base.txt"), "{page}");
    assert!(page.contains("Rebase and merge"), "{page}");

    // Somebody lands the next one with a plain push.
    world
        .git(&["checkout", "--quiet", "-B", "pushed", "FETCH_HEAD"])
        .await;
    world.commit("c.txt", "c\n", "add c").await;
    world.push("pushed").await;
    world
        .tool("open", json!({"head": "pushed", "title": "By hand"}))
        .await;
    world.push("pushed:main").await;
    world
        .until(3, "landed by a push", |p| p["state"] == "merged")
        .await;

    // Deleting a branch closes its pull request.
    world.push(":refs/heads/stacked").await;
    world
        .until(2, "was closed", |p| p["state"] == "closed")
        .await;
    let open = world.tool("list", json!({})).await;
    assert_eq!(open["pulls"], json!([]), "{open}");
    for (page, route) in [
        ("pulls", ""),
        ("pulls-by-state", "state/merged"),
        ("new", "new"),
    ] {
        let path = format!("{REPO}/extensions/{ID}/render/{page}");
        let doc = api(http, base, &path, json!({"route": route})).await;
        assert_eq!(doc["v"], 2, "{page}: {doc}");
    }
}
