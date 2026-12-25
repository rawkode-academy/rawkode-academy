//! Pull requests through the real stack: the extension opens them, follows pushes and has the
//! forge land them on the Git host.

use std::path::Path;
use std::time::Instant;

use reqwest::Client;
use serde_json::{Value, json};
use tartan::SyncReport;
use tartan_forge::ci::{FakeRunnerBackend, FakeScript};

use super::{DEADLINE, api, common, run, token};

const ID: &str = "pulls.tartan.rawkode.academy";
const REPO: &str = "/-/api/tree/acme/proposals/-";
pub(super) const CONFIG: &str = r#"package tartan
extensions: "pulls.tartan.rawkode.academy": {
	version: "0.6.0"
	settings: {
		protected: ["main"]
		checks: [{project: "default", pipeline: "default"}]
	}
}
"#;

/// A repository in the test's forge, its work tree and one extension on it.
#[derive(Clone)]
pub(super) struct World<'a> {
    pub extension: &'static str,
    pub repo: &'static str,
    pub http: &'a Client,
    pub base: &'a str,
    pub work: &'a Path,
    pub url: String,
    pub auth: String,
}

impl World<'_> {
    pub async fn git(&self, args: &[&str]) -> String {
        run(self.work, "git", args).await
    }

    pub async fn commit(&self, file: &str, text: &str, message: &str) -> String {
        std::fs::write(self.work.join(file), text).expect("write");
        self.git(&["add", "."]).await;
        self.git(&["commit", "--quiet", "-m", message]).await;
        self.git(&["rev-parse", "HEAD"]).await
    }

    pub async fn push(&self, refspec: &str) {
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

    pub async fn tool(&self, name: &str, body: Value) -> Value {
        let path = format!("{}/extensions/{}/tools/{name}", self.repo, self.extension);
        api(self.http, self.base, &path, body).await
    }

    /// Waits until the pushed configuration has installed the extension.
    pub async fn installed(&self) {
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
            if listed.contains(self.extension) {
                return;
            }
            assert!(start.elapsed() < DEADLINE, "never installed: {listed}");
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        }
    }

    pub async fn refused(&self, name: &str, body: Value, signed_in: bool) -> u16 {
        let mut request = self
            .http
            .post(format!(
                "{}{}/extensions/{}/tools/{name}",
                self.base, self.repo, self.extension
            ))
            .json(&body);
        if signed_in {
            request = request.bearer_auth(token());
        }
        request.send().await.expect("answers").status().as_u16()
    }

    /// Waits until the one required check says `verdict`.
    async fn checked(&self, number: u64, verdict: &str) {
        self.read_until(number, verdict, |read| {
            read["checks"][0]["verdict"] == verdict
        })
        .await;
    }

    async fn until(&self, number: u64, what: &str, found: impl Fn(&Value) -> bool) -> Value {
        self.read_until(number, what, |read| found(&read["pull"]))
            .await
    }

    async fn read_until(&self, number: u64, what: &str, found: impl Fn(&Value) -> bool) -> Value {
        let start = Instant::now();
        loop {
            let read = self.tool("get", json!({"number": number})).await;
            if found(&read) {
                return read;
            }
            assert!(start.elapsed() < DEADLINE, "#{number} never {what}: {read}");
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        }
    }
}

pub(super) async fn pulls(
    http: &Client,
    base: &str,
    dir: &Path,
    writer: &str,
    runner: &FakeRunnerBackend,
    sync: impl AsyncFn(&common::ModuleSource) -> SyncReport,
) {
    let modules = common::ModuleSource::default();
    modules.add_extension_modules();
    let package = common::package("TARTAN_PULLS_PACKAGE");
    modules.publish(&package, &package.manifest.raw, None).await;
    let report = sync(&modules).await;
    assert!(
        report.registered.contains(&format!("{ID}@0.6.0")),
        "{report:?}"
    );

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
        extension: ID,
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
    runner.script_for_head(
        &one,
        FakeScript::TaskFailure {
            exit_code: 1,
            report_bytes: None,
        },
    );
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
    world.checked(1, "failed").await;
    let two = world.commit("b.txt", "b\n", "add b").await;
    runner.script_for_head(&two, FakeScript::Hanging);
    world.push("topic").await;
    world
        .until(1, "followed the push", |p| p["head_sha"] == two.as_str())
        .await;
    world.tool("ready", json!({"number": 1})).await;

    // CI compares the branch with main, not with the push before, and nothing lands until it
    // has passed.
    world.checked(1, "running").await;
    assert_eq!(
        world.refused("merge", json!({"number": 1}), true).await,
        409
    );
    let page = api(
        http,
        base,
        &format!("{REPO}/extensions/{ID}/render/pull"),
        json!({"route": "1"}),
    )
    .await
    .to_string();
    assert!(page.contains("Required checks"), "{page}");
    assert!(!page.contains("Rebase and merge"), "{page}");
    let start = Instant::now();
    let attempt = loop {
        let calls = runner.create_calls();
        if let Some(call) = calls.iter().find(|call| call.head_sha == two) {
            assert_eq!(call.base_sha.as_deref(), Some(first.as_str()));
            break call.attempt_id.clone();
        }
        assert!(start.elapsed() < DEADLINE, "never started");
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    };
    assert!(runner.complete_attempt(&attempt, FakeScript::default()));
    world.checked(1, "passed").await;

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
    world.checked(2, "passed").await;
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
    from_a_fork(&world, dir, runner).await;
}

/// Somebody's fork on another server: its branch is proposed, looked at, built and landed.
async fn from_a_fork(world: &World<'_>, dir: &Path, runner: &FakeRunnerBackend) {
    let forks = dir.join("forks");
    let fork = forks.join("api.git");
    std::fs::create_dir_all(&fork).expect("create the fork");
    run(&fork, "git", &["init", "--quiet", "--bare"]).await;
    let remote = format!("https://{}/api", serve_forks(forks).await);
    let to_fork = async |refspec: &str| {
        let fork = fork.to_str().expect("UTF-8 path");
        world
            .git(&["push", "--quiet", "--force", fork, refspec])
            .await
    };
    world
        .git(&["-c", &world.auth, "fetch", "--quiet", &world.url, "main"])
        .await;
    world
        .git(&["checkout", "--quiet", "-B", "fix", "FETCH_HEAD"])
        .await;
    let main = world.git(&["rev-parse", "FETCH_HEAD"]).await;
    let one = world.commit("fork.txt", "one\n", "from a fork").await;
    to_fork("fix").await;

    // What cannot be fetched is said on the pull request, which then closes.
    let opened = world
        .tool(
            "open",
            json!({"remote": remote, "head": "nothing", "title": "No such branch"}),
        )
        .await;
    assert_eq!(opened["pull"]["head_sha"], "", "{opened}");
    let failed = world.until(4, "failed", |p| p["state"] == "closed").await;
    assert_eq!(
        failed["pull"]["problem"]["code"], "branch_missing",
        "{failed}"
    );

    // Whoever may take part proposes it, and nothing more.
    let carol = common::sign_in(world.base, "carol.test", "/", None)
        .await
        .session();
    let as_carol = async |name: &str, body: Value| {
        let response = common::browser()
            .post(format!("{}{REPO}/extensions/{ID}/tools/{name}", world.base))
            .header("cookie", format!("tartan_session={carol}"))
            .header("origin", world.base)
            .json(&body)
            .send()
            .await
            .expect("answers");
        let status = response.status().as_u16();
        (status, response.json::<Value>().await.unwrap_or_default())
    };
    let (status, _) = as_carol("open", json!({"head": "large", "title": "Not mine"})).await;
    assert_eq!(status, 403);
    let open = json!({"remote": remote, "head": "fix", "title": "Fix it"});
    let (status, opened) = as_carol("open", open.clone()).await;
    assert_eq!(
        (status, &opened["pull"]["number"]),
        (200, &json!(5)),
        "{opened}"
    );
    let (_, again) = as_carol("open", open).await;
    assert_eq!(again["pull"]["number"], 5, "{again}");
    let (status, _) = as_carol("edit", json!({"number": 4, "title": "Not mine"})).await;
    assert_eq!(status, 403);
    let fetched = world
        .until(5, "was fetched", |p| {
            p["head_sha"] != "" || !p["problem"].is_null()
        })
        .await;
    assert_eq!(fetched["pull"]["head_sha"], one.as_str(), "{fetched}");
    assert_eq!(world.tip("fix").await, "", "it makes no branch");

    // Its changes can be read here before anything runs.
    let page = async || {
        api(
            world.http,
            world.base,
            &format!("{REPO}/extensions/{ID}/render/pull"),
            json!({"route": "5"}),
        )
        .await
        .to_string()
    };
    let shown = page().await;
    assert!(shown.contains("Approve and run CI"), "{shown}");
    let change: Value = world
        .http
        .get(format!("{}{REPO}/code/commit/{one}", world.base))
        .bearer_auth(token())
        .send()
        .await
        .expect("answers")
        .json()
        .await
        .expect("JSON");
    assert!(
        change["patch"]
            .as_str()
            .is_some_and(|patch| patch.contains("+one")),
        "{change}"
    );

    // CI starts for a branch pushed afterwards, so it has seen the proposal and left it alone.
    world
        .git(&["checkout", "--quiet", "-B", "marker", "FETCH_HEAD"])
        .await;
    let marker = world.commit("marker.txt", "m\n", "marker").await;
    world.push("marker").await;
    let calls_for = |sha: &str| {
        let calls = runner.create_calls();
        calls
            .into_iter()
            .filter(|call| call.head_sha == sha)
            .collect::<Vec<_>>()
    };
    let started = async |sha: &str| {
        let start = Instant::now();
        loop {
            if let Some(call) = calls_for(sha).pop() {
                return call;
            }
            assert!(start.elapsed() < DEADLINE, "CI never started for {sha}");
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        }
    };
    started(&marker).await;
    assert_eq!(calls_for(&one).len(), 0, "nobody approved it");
    assert_eq!(
        world.refused("merge", json!({"number": 5}), true).await,
        409
    );
    // Nor can anybody who pushes go around it.
    let refused = tokio::process::Command::new("git")
        .args(["-c", &world.auth, "push", &world.url])
        .arg(format!("{one}:refs/pulls/5/checks"))
        .current_dir(world.work)
        .output()
        .await
        .expect("run git");
    assert!(!refused.status.success());
    assert_eq!(calls_for(&one).len(), 0);

    // A push there changes nothing here until it is fetched, and then approving what was seen
    // before is refused.
    world.git(&["checkout", "--quiet", "fix"]).await;
    let two = world.commit("fork.txt", "two\n", "more").await;
    to_fork("fix").await;
    let (status, updated) = as_carol("update", json!({"number": 5})).await;
    assert_eq!(status, 200, "{updated}");
    world
        .until(5, "was fetched again", |p| p["head_sha"] == two.as_str())
        .await;
    let approve = |sha: &str| json!({"number": 5, "expected_head": sha});
    for name in ["approve", "merge"] {
        assert_eq!(as_carol(name, approve(&two)).await.0, 403, "{name}");
    }
    assert_eq!(world.refused("approve", approve(&one), true).await, 409);
    assert!(matches!(
        world.refused("approve", approve(&two), false).await,
        401 | 403
    ));
    world.tool("approve", approve(&two)).await;
    let call = started(&two).await;
    assert_eq!(call.ref_name, "refs/pulls/5/checks");
    assert_eq!(call.trust_tier, "untrusted");
    assert_eq!(call.base_sha.as_deref(), Some(main.as_str()));
    world.checked(5, "passed").await;
    assert_eq!(calls_for(&one).len(), 0);

    // Each commit needs its own approval.
    let three = world.commit("fork.txt", "three\n", "and more").await;
    to_fork("fix").await;
    world.tool("update", json!({"number": 5})).await;
    world
        .until(5, "was fetched once more", |p| {
            p["head_sha"] == three.as_str()
        })
        .await;
    world.checked(5, "missing").await;
    assert!(page().await.contains("Approve and run CI"));
    world.tool("approve", approve(&three)).await;
    world.checked(5, "passed").await;

    world
        .tool("merge", json!({"number": 5, "expected_head": three}))
        .await;
    let landed = world
        .until(5, "landed", |p| {
            p["state"] == "merged" || !p["problem"].is_null()
        })
        .await;
    assert_eq!(landed["pull"]["merged_sha"], three.as_str(), "{landed}");
    assert_eq!(world.tip("main").await, three);
}

/// Serves the bare repositories in `dir` as any Git server would, and answers its address.
async fn serve_forks(dir: std::path::PathBuf) -> String {
    use axum::body::Body;
    use axum::http::{Request, Response, StatusCode};
    use tokio::io::AsyncWriteExt as _;

    let answer = async move |request: Request<Body>| {
        let (parts, body) = request.into_parts();
        let header = |name: &str| {
            parts
                .headers
                .get(name)
                .and_then(|value| value.to_str().ok())
                .unwrap_or_default()
                .to_owned()
        };
        // Like many servers, it knows a repository only by its address with `.git`.
        if !parts.uri.path().contains(".git/") {
            return Response::builder()
                .status(StatusCode::MOVED_PERMANENTLY)
                .header("location", "/elsewhere")
                .body(Body::empty())
                .expect("a response");
        }
        let mut child = tokio::process::Command::new("git")
            .arg("http-backend")
            .env("GIT_PROJECT_ROOT", &dir)
            .env("GIT_HTTP_EXPORT_ALL", "1")
            .env("PATH_INFO", parts.uri.path())
            .env("QUERY_STRING", parts.uri.query().unwrap_or_default())
            .env("REQUEST_METHOD", parts.method.as_str())
            .env("CONTENT_TYPE", header("content-type"))
            .env("HTTP_CONTENT_ENCODING", header("content-encoding"))
            .env("GIT_PROTOCOL", header("git-protocol"))
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .expect("run git http-backend");
        let bytes = axum::body::to_bytes(body, usize::MAX).await.expect("body");
        let mut stdin = child.stdin.take().expect("piped");
        stdin.write_all(&bytes).await.expect("send");
        drop(stdin);
        let output = child.wait_with_output().await.expect("answers").stdout;
        let end = output
            .windows(4)
            .position(|four| four == b"\r\n\r\n")
            .expect("headers");
        let mut response = Response::builder();
        for line in String::from_utf8_lossy(&output[..end]).lines() {
            let (name, value) = line.split_once(": ").expect("a header");
            response = if name == "Status" {
                response.status(value[..3].parse::<u16>().expect("a status"))
            } else {
                response.header(name, value)
            };
        }
        response
            .body(Body::from(output[end + 4..].to_vec()))
            .expect("a response")
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("listen");
    let address = listener.local_addr().expect("address").to_string();
    tokio::spawn(async move { axum::serve(listener, axum::Router::new().fallback(answer)).await });
    address
}
