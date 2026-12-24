//! People who are no owners of the forge, let into one repository by the `access` of its
//! `tartan.cue`: what they may push, propose and land through the real stack.

use std::path::Path;
use std::time::Instant;

use reqwest::Client;
use serde_json::{Value, json};
use tartan_forge::ci::FakeRunnerBackend;

use super::pulls::{CONFIG, World};
use super::{DEADLINE, common, run};

const ID: &str = "pulls.tartan.rawkode.academy";
const REPO: &str = "/-/api/tree/acme/proposals/-";

/// The sessions of an owner and of two people the repository lets in.
pub(super) struct Sessions {
    pub alice: String,
    /// Alice's session in her browser.
    pub alice_browser: String,
    pub bob: String,
    pub carol: String,
}

/// Somebody at their own machine.
pub(super) struct Person<'a> {
    pub http: &'a Client,
    pub base: &'a str,
    /// The repository's path.
    pub repo: &'a str,
    pub url: &'a str,
    pub work: &'a Path,
    pub session: &'a str,
    /// Whether the session is a browser's, which comes as a cookie.
    pub browser: bool,
}

impl Person<'_> {
    pub async fn send(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<Value>,
    ) -> (u16, Value) {
        let mut request = self.http.request(method, format!("{}{path}", self.base));
        request = if self.browser {
            request
                .header("cookie", format!("tartan_session={}", self.session))
                .header("origin", self.base)
        } else {
            request.bearer_auth(self.session)
        };
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = request.send().await.expect("answers");
        let status = response.status().as_u16();
        (status, response.json().await.unwrap_or(Value::Null))
    }

    pub async fn get(&self, path: &str) -> (u16, Value) {
        self.send(reqwest::Method::GET, path, None).await
    }

    pub async fn tool(&self, name: &str, body: Value) -> (u16, Value) {
        let path = format!("/-/api/tree/{}/-/extensions/{ID}/tools/{name}", self.repo);
        self.send(reqwest::Method::POST, &path, Some(body)).await
    }

    /// Git's exit and what it said, with an access token or a Git token for the CLI session.
    pub async fn git(&self, args: &[&str]) -> (bool, String) {
        let secret = if self.session.starts_with("tartan_pat_") {
            self.session.to_owned()
        } else {
            let (_, answer) =
                common::git_token(self.base, self.session, self.url, "repo:read repo:write").await;
            match answer["access_token"].as_str() {
                Some(secret) => secret.to_owned(),
                None => return (false, answer.to_string()),
            }
        };
        let output = tokio::process::Command::new("git")
            .arg("-c")
            .arg(format!("http.extraHeader=Authorization: Bearer {secret}"))
            .args(args)
            .current_dir(self.work)
            .env("GIT_TERMINAL_PROMPT", "0")
            .output()
            .await
            .expect("run git");
        let said = [output.stdout, output.stderr].concat();
        (
            output.status.success(),
            String::from_utf8_lossy(&said).into_owned(),
        )
    }

    pub async fn pushes(&self, refspecs: &[&str]) {
        let (ok, said) = self.git(&[&["push", self.url], refspecs].concat()).await;
        assert!(ok, "{refspecs:?}: {said}");
    }

    pub async fn is_refused(&self, refspecs: &[&str], why: &str) {
        let (ok, said) = self.git(&[&["push", self.url], refspecs].concat()).await;
        assert!(!ok && said.contains(why), "{refspecs:?}: {said}");
    }

    /// Waits until the pushed configuration gives them `permission`.
    pub async fn until_holds(&self, permission: &str) {
        let start = Instant::now();
        loop {
            let (_, seen) = self
                .get(&format!("/-/api/tree/{}/-/contributions", self.repo))
                .await;
            let rights = seen["rights"].as_array().cloned().unwrap_or_default();
            if rights.contains(&json!(permission)) {
                return;
            }
            assert!(
                start.elapsed() < DEADLINE,
                "never held {permission}: {seen}"
            );
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        }
    }

    /// Allows this person's Git to push to the protected main, from their browser.
    pub async fn allows_main(&self, browser: &str) {
        let ask = json!({"repo": self.repo, "device": "laptop"});
        let (status, asked) = self
            .send(reqwest::Method::POST, "/-/auth/allow-main", Some(ask))
            .await;
        assert_eq!(status, 200, "{asked}");
        let request = asked["request"].as_str().expect("a request");
        let status = common::tt::answer_allow_main(self.base, browser, request, true).await;
        assert_eq!(status, 204);
    }

    /// Waits until a notice that says `summary` is in their inbox.
    pub async fn is_told(&self, summary: &str) {
        let start = Instant::now();
        loop {
            let (_, inbox) = self.get("/-/api/notifications").await;
            if inbox.to_string().contains(summary) {
                return;
            }
            assert!(start.elapsed() < DEADLINE, "never told {summary}: {inbox}");
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        }
    }

    pub async fn until_hidden(&self) {
        let start = Instant::now();
        while self.git(&["ls-remote", self.url]).await.0 {
            assert!(start.elapsed() < DEADLINE, "still sees the repository");
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        }
    }

    pub async fn until(&self, number: u64, what: &str, found: impl Fn(&Value) -> bool) -> Value {
        let start = Instant::now();
        loop {
            let (_, read) = self.tool("get", json!({"number": number})).await;
            if found(&read["pull"]) {
                return read["pull"].clone();
            }
            assert!(start.elapsed() < DEADLINE, "#{number} never {what}: {read}");
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        }
    }
}

/// `CONFIG` without its required check, of a private repository nobody is named in.
fn private_config() -> String {
    let config = CONFIG.replace(
        "checks: [{project: \"default\", pipeline: \"default\"}]",
        "",
    );
    format!("{config}private: true\n")
}

/// `private_config`, letting Bob and Carol in.
fn config(bob: &str) -> String {
    let config = private_config();
    format!(
        "{config}
access: {{
	roles: {{
		contributor: permissions: [\"branches.push\", \"pulls.open\", \"builds.read\"]
		maintainer: permissions: [\"pulls.*\", \"builds.trusted\"]
	}}
	groups: friends: {{members: [\"bob\", \"carol\"], roles: [\"contributor\"]}}
	users: {{
		bob: {{{bob}}}
		carol: {{identity: \"devnet:sub:carol\", roles: [\"maintainer\"]}}
	}}
}}
"
    )
}

pub(super) async fn contributors(
    http: &Client,
    base: &str,
    dir: &Path,
    owner_token: &str,
    runner: &FakeRunnerBackend,
    sessions: Sessions,
) {
    let work = dir.join("contributors");
    std::fs::create_dir_all(&work).expect("create work directory");
    let url = format!("{base}/acme/proposals.git");
    let person = |session| Person {
        http,
        base,
        repo: "acme/proposals",
        url: &url,
        work: &work,
        session,
        browser: false,
    };
    let alice = person(&sessions.alice);
    let bob = person(&sessions.bob);
    let carol = person(&sessions.carol);
    let world = World {
        extension: ID,
        repo: REPO,
        http,
        base,
        work: &work,
        url: url.clone(),
        auth: format!("http.extraHeader=Authorization: Bearer {owner_token}"),
    };

    run(&work, "git", &["init", "--quiet", "-b", "main"]).await;
    world
        .git(&["-c", &world.auth, "fetch", "--quiet", &url, "main"])
        .await;
    world
        .git(&["reset", "--quiet", "--hard", "FETCH_HEAD"])
        .await;
    // Until a private repository names them, it does not exist for them.
    world
        .commit("tartan.cue", &private_config(), "make it private")
        .await;
    alice.allows_main(&sessions.alice_browser).await;
    alice.pushes(&["main"]).await;
    bob.until_hidden().await;
    assert!(matches!(
        bob.get(&format!("{REPO}/projects")).await.0,
        403 | 404
    ));

    world
        .commit("tartan.cue", &config(""), "let people in")
        .await;
    alice.pushes(&["main"]).await;
    bob.until_holds("branches.push").await;
    carol.until_holds("pulls.*").await;

    // An owner's token no longer pushes what says who has access; the owner does.
    let token = person(owner_token);
    world.commit("note.txt", "note\n", "note").await;
    token.is_refused(&["main"], "open a pull request").await;
    alice.pushes(&["main"]).await;

    // Bob pushes branches, and nothing else.
    assert_eq!(bob.get(&format!("{REPO}/projects")).await.0, 200);
    world.git(&["checkout", "--quiet", "-b", "bobs"]).await;
    let head = world.commit("bob.txt", "bob\n", "from bob").await;
    bob.pushes(&["bobs"]).await;
    bob.is_refused(&["bobs:main"], "main").await;
    bob.is_refused(&["bobs:refs/tags/v9"], "tags.push").await;
    bob.is_refused(&["bobs:more", "bobs:refs/tags/v9"], "tags.push")
        .await;
    let (_, listed) = bob.git(&["ls-remote", &url]).await;
    assert!(
        !listed.contains("refs/heads/more") && !listed.contains("refs/tags/v9"),
        "one refused ref refuses the push: {listed}"
    );

    // CI runs what he pushed, without trusting it.
    let start = Instant::now();
    let tier = loop {
        let calls = runner.create_calls();
        if let Some(call) = calls.iter().find(|call| call.head_sha == head) {
            break call.trust_tier.clone();
        }
        assert!(start.elapsed() < DEADLINE, "never started");
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    };
    assert_eq!(tier, "untrusted");
    assert_eq!(bob.get(&format!("{REPO}/ci/runs")).await.0, 200);
    let (status, _) = bob
        .send(
            reqwest::Method::POST,
            &format!("{REPO}/ci/dispatch"),
            Some(json!({"ref": "refs/heads/bobs"})),
        )
        .await;
    assert_eq!(status, 403);

    // He opens a pull request and edits it, and somebody else lands it.
    let (status, opened) = bob
        .tool("open", json!({"head": "bobs", "title": "From Bob"}))
        .await;
    assert_eq!(status, 200, "{opened}");
    let number = opened["pull"]["number"].as_u64().expect("a number");
    let edit = json!({"number": number, "title": "By Bob"});
    assert_eq!(bob.tool("edit", edit).await.0, 200);
    let merge = json!({"number": number, "expected_head": head});
    assert_eq!(bob.tool("merge", merge.clone()).await.0, 403);
    let (status, answer) = carol.tool("merge", merge).await;
    assert_eq!(status, 200, "{answer}");
    carol
        .until(number, "landed", |pull| pull["state"] == "merged")
        .await;

    // A change to who may do what is said on the pull request, and Carol, who lands
    // everything else, does not land it.
    world
        .git(&["-c", &world.auth, "fetch", "--quiet", &url, "main"])
        .await;
    let from = world.git(&["rev-parse", "FETCH_HEAD"]).await;
    world
        .git(&["checkout", "--quiet", "-B", "more", "FETCH_HEAD"])
        .await;
    let more = config("permissions: [\"tags.push\"]");
    let to = world.commit("tartan.cue", &more, "more for bob").await;
    bob.pushes(&["more"]).await;
    let changes = format!("{REPO}/access/changes?from={from}&to={to}");
    let (status, difference) = carol.get(&changes).await;
    assert_eq!(status, 200, "{difference}");
    assert_eq!(
        difference,
        json!({"valid": true, "changes": [{
            "name": "bob", "identity": "user:bob", "gains": ["tags.push"], "loses": [],
        }]})
    );
    let (_, opened) = bob
        .tool("open", json!({"head": "more", "title": "More for Bob"}))
        .await;
    let number = opened["pull"]["number"].as_u64().expect("a number");
    let path = format!("{REPO}/extensions/{ID}/render/pull");
    let route = json!({"route": number.to_string()});
    let (_, page) = carol.send(reqwest::Method::POST, &path, Some(route)).await;
    assert!(page.to_string().contains("accessChanges"), "{page}");
    let merge = json!({"number": number, "expected_head": to});
    assert_eq!(carol.tool("merge", merge.clone()).await.0, 200);
    let refused = carol
        .until(number, "answered", |pull| pull["state"] != "merging")
        .await;
    assert_eq!(refused["state"], "open", "{refused}");
    let message = refused["problem"]["message"].as_str().unwrap_or_default();
    assert!(
        message.contains("bob") && message.contains("access.change"),
        "{refused}"
    );
    assert_eq!(alice.tool("merge", merge).await.0, 200);
    alice
        .until(number, "landed", |pull| pull["state"] == "merged")
        .await;
    bob.until_holds("tags.push").await;
    bob.pushes(&["bobs:refs/tags/v9"]).await;

    // Once the repository no longer names them, it is gone for them again.
    world
        .git(&["-c", &world.auth, "fetch", "--quiet", &url, "main"])
        .await;
    world
        .git(&["checkout", "--quiet", "-B", "main", "FETCH_HEAD"])
        .await;
    world
        .commit("tartan.cue", &private_config(), "close it again")
        .await;
    alice.pushes(&["main"]).await;
    bob.until_hidden().await;
}
