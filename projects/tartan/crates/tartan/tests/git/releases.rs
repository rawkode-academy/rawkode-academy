//! Releases through the real stack: notes from the commits, tags created by the forge or pushed
//! by hand, and a project with releases of its own beside the repository's.

use std::path::Path;
use std::time::Instant;

use reqwest::Client;
use serde_json::{Value, json};
use tartan::SyncReport;

use super::pulls::World;
use super::{DEADLINE, api, common, token};

const ID: &str = "releases.tartan.rawkode.academy";
const REPO: &str = "/-/api/tree/acme/shipping/-";
const WEB: &str = "/-/api/tree/acme/shipping/-/projects/web";
const CONFIG: &str = r#"package tartan
extensions: "releases.tartan.rawkode.academy": {version: "0.3.0", settings: {}}
"#;

impl World<'_> {
    /// The commit a tag stands for on the Git host, empty when it does not exist.
    async fn tagged(&self, tag: &str) -> String {
        let name = format!("refs/tags/{tag}^{{}}");
        let listed = self
            .git(&["-c", &self.auth, "ls-remote", &self.url, &name])
            .await;
        listed.split('\t').next().unwrap_or_default().to_owned()
    }

    /// Waits until a version's state is `state`, also before the version exists.
    async fn becomes(&self, version: &str, state: &str) -> Value {
        let start = Instant::now();
        loop {
            let listed = self.tool("list", json!({})).await;
            let releases = listed["releases"].as_array().expect("a list");
            if releases
                .iter()
                .any(|r| r["version"] == version && r["state"] == state)
            {
                return self.tool("get", json!({"version": version})).await["release"].clone();
            }
            assert!(
                start.elapsed() < DEADLINE,
                "{version} never {state}: {listed}"
            );
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        }
    }

    async fn versions(&self) -> Vec<String> {
        let listed = self.tool("list", json!({})).await;
        listed["releases"]
            .as_array()
            .expect("a list")
            .iter()
            .map(|r| r["version"].as_str().expect("a version").to_owned())
            .collect()
    }

    /// Publishes a draft and returns the release.
    async fn publishes(&self, version: &str) -> Value {
        let asked = self.tool("publish", json!({"version": version})).await;
        assert_eq!(asked["release"]["state"], "publishing", "{asked}");
        self.becomes(version, "published").await
    }
}

fn notes(answer: &Value) -> &str {
    answer["release"]["notes"].as_str().expect("notes")
}

pub(super) async fn releases(
    http: &Client,
    base: &str,
    dir: &Path,
    identity: &common::IdentityWorld,
    sync: impl AsyncFn(&common::ModuleSource) -> SyncReport,
) {
    let modules = common::ModuleSource::default();
    modules.add_extension_modules();
    let package = common::package("TARTAN_RELEASES_PACKAGE");
    modules.publish(&package, &package.manifest.raw, None).await;
    let report = sync(&modules).await;
    assert!(
        report.registered.contains(&format!("{ID}@0.3.0")),
        "{report:?}"
    );

    let work = dir.join("shipping");
    for part in ["cue.mod", "packages/web"] {
        std::fs::create_dir_all(work.join(part)).expect("create work directory");
    }
    let created = api(
        http,
        base,
        "/-/api/tree/acme",
        json!({"kind": "repo", "slug": "shipping"}),
    )
    .await;
    let repo = World {
        extension: ID,
        repo: REPO,
        http,
        base,
        work: &work,
        url: created["clone_url"].as_str().expect("clone URL").to_owned(),
        auth: format!("http.extraHeader=Authorization: Bearer {}", token()),
    };
    let web = World {
        repo: WEB,
        ..repo.clone()
    };
    for (file, text) in [
        ("cue.mod/module.cue", common::PLAIN_MODULE),
        ("packages/web/env.cue", "package cuenv\n\nname: \"web\"\n"),
        ("packages/web/tartan.cue", CONFIG),
    ] {
        std::fs::write(work.join(file), text).expect("write");
    }
    repo.git(&["init", "--quiet", "-b", "main"]).await;
    let first = repo.commit("tartan.cue", CONFIG, "configure").await;
    // This one is older than the installation.
    repo.git(&["tag", "v1.0.0"]).await;
    repo.push("main").await;
    repo.push("v1.0.0").await;
    repo.installed().await;
    web.installed().await;
    let adopted = repo.becomes("1.0.0", "published").await;
    assert_eq!(adopted["commit"], first.as_str());

    drafts_and_publishes(&repo).await;
    projects_have_their_own(&repo, &web).await;
    follows_pushed_tags(&repo).await;
    withdraws(&repo).await;

    for (world, page, route) in [
        (&repo, "releases", ""),
        (&repo, "new", "new"),
        (&repo, "release", "1.1.0"),
        (&repo, "attach", "1.1.0/attach"),
        (&repo, "withdraw", "1.1.0/withdraw"),
        (&repo, "latest-release", ""),
        (&web, "releases", ""),
        (&web, "release", "0.1.0"),
    ] {
        let path = format!("{}/extensions/{ID}/render/{page}", world.repo);
        let doc = api(http, base, &path, json!({"route": route})).await;
        assert_eq!(doc["v"], 2, "{page}: {doc}");
    }
    signed_releases(&repo, identity).await;
}

async fn drafts_and_publishes(repo: &World<'_>) {
    repo.commit("a.txt", "a\n", "feat: add a").await;
    let two = repo
        .commit("packages/web/b.txt", "b\n", "fix(web): mend b")
        .await;
    repo.push("main").await;
    let unreleased = repo.tool("unreleased", json!({})).await;
    assert_eq!(unreleased["since"], "1.0.0", "{unreleased}");
    assert_eq!(unreleased["next"], "1.1.0", "{unreleased}");
    assert_eq!(unreleased["commits"].as_array().map(Vec::len), Some(2));
    for tool in ["unreleased", "draft"] {
        let status = repo.refused(tool, json!({}), false).await;
        assert!(matches!(status, 401 | 403), "{tool}: {status}");
    }

    let drafted = repo.tool("draft", json!({})).await;
    assert_eq!(drafted["release"]["version"], "1.1.0", "{drafted}");
    assert_eq!(drafted["release"]["state"], "draft");
    assert_eq!(drafted["release"]["commit"], two.as_str());
    assert_eq!(drafted["release"]["previous"], "1.0.0");
    assert!(
        notes(&drafted).contains("## Features\n\n- add a ("),
        "{drafted}"
    );
    assert!(notes(&drafted).contains("- **web:** mend b ("), "{drafted}");
    assert_eq!(repo.refused("draft", json!({}), true).await, 409);
    assert_eq!(repo.tagged("v1.1.0").await, "", "a draft has no tag");

    // The branch moves on, and the draft goes with it only when asked.
    let three = repo.commit("c.txt", "c\n", "feat: add c").await;
    repo.push("main").await;
    let moved = repo.tool("update", json!({"version": "1.1.0"})).await;
    assert_eq!(moved["release"]["commit"], three.as_str());
    assert!(notes(&moved).contains("- add c ("), "{moved}");
    let stale = json!({"version": "1.1.0", "expected_commit": two});
    assert_eq!(repo.refused("publish", stale, true).await, 409);

    let published = repo.publishes("1.1.0").await;
    assert_eq!(published["problem"], Value::Null, "{published}");
    assert!(!published["published_by"].is_null(), "{published}");
    assert_eq!(repo.tagged("v1.1.0").await, three);
    repo.git(&[
        "-c", &repo.auth, "fetch", "--quiet", &repo.url, "tag", "v1.1.0",
    ])
    .await;
    let tag = repo.git(&["cat-file", "tag", "v1.1.0"]).await;
    assert!(tag.contains("\n\n1.1.0\n\n## Features\n\n- add"), "{tag}");
    let latest = repo.tool("latest", json!({})).await;
    assert_eq!(latest["release"]["version"], "1.1.0");
    for tool in ["publish", "discard"] {
        let refused = repo.refused(tool, json!({"version": "1.1.0"}), true).await;
        assert_eq!(refused, 409, "{tool}");
    }
}

async fn projects_have_their_own(repo: &World<'_>, web: &World<'_>) {
    assert_eq!(web.versions().await, [""; 0]);
    let first = web.tool("draft", json!({})).await;
    assert_eq!(first["release"]["version"], "0.1.0", "{first}");
    assert_eq!(first["release"]["tag"], "web/v0.1.0");
    web.publishes("0.1.0").await;
    assert!(!web.tagged("web/v0.1.0").await.is_empty());

    // Only what touches the project counts for it.
    repo.commit("d.txt", "d\n", "feat: add d").await;
    repo.commit("packages/web/e.txt", "e\n", "fix: mend e")
        .await;
    repo.push("main").await;
    let second = web.tool("draft", json!({})).await;
    assert_eq!(second["release"]["version"], "0.1.1", "{second}");
    assert!(notes(&second).contains("mend e"), "{second}");
    assert!(!notes(&second).contains("add d"), "{second}");
    web.tool("discard", json!({"version": "0.1.1"})).await;
    assert_eq!(web.versions().await, ["0.1.0"]);
    assert_eq!(repo.versions().await, ["1.1.0", "1.0.0"]);
}

async fn follows_pushed_tags(repo: &World<'_>) {
    repo.git(&["tag", "-a", "-m", "try it", "v1.2.0-rc.1"])
        .await;
    repo.push("v1.2.0-rc.1").await;
    let tried = repo.becomes("1.2.0-rc.1", "published").await;
    assert_eq!(tried["prerelease"], true);
    assert_eq!(tried["commit"], repo.git(&["rev-parse", "HEAD"]).await);
    assert!(
        tried["notes"].as_str().is_some_and(|n| n.contains("add d")),
        "{tried}"
    );
    let latest = repo.tool("latest", json!({})).await;
    assert_eq!(latest["release"]["version"], "1.1.0", "not a pre-release");

    // A draft whose tag somebody pushes is published with the notes it has.
    repo.tool("draft", json!({"notes": "By hand."})).await;
    repo.git(&["tag", "v1.2.0"]).await;
    repo.push("v1.2.0").await;
    let pushed = repo.becomes("1.2.0", "published").await;
    assert_eq!(pushed["notes"], "By hand.");
    assert_eq!(
        repo.versions().await,
        ["1.2.0", "1.2.0-rc.1", "1.1.0", "1.0.0"]
    );
    repo.push(":refs/tags/v1.2.0").await;
    repo.becomes("1.2.0", "draft").await;
    repo.tool("discard", json!({"version": "1.2.0"})).await;
    let gone = repo.refused("get", json!({"version": "1.2.0"}), true).await;
    assert_eq!(gone, 404);
}

async fn withdraws(repo: &World<'_>) {
    let file = json!({
        "version": "1.1.0",
        "name": "tool.tar.gz",
        "url": "https://example.com/tool.tar.gz",
    });
    let attached = repo.tool("attach", file).await;
    assert_eq!(attached["release"]["assets"][0]["name"], "tool.tar.gz");
    let why = json!({"version": "1.1.0", "reason": "It loses data."});
    repo.tool("withdraw", why).await;
    let latest = repo.tool("latest", json!({})).await;
    assert_eq!(latest["release"]["version"], "1.0.0");
    assert!(!repo.tagged("v1.1.0").await.is_empty(), "the tag stays");
    repo.tool("restore", json!({"version": "1.1.0"})).await;
    let read = repo.tool("get", json!({"version": "1.1.0"})).await;
    let actions: Vec<_> = read["history"]
        .as_array()
        .expect("a history")
        .iter()
        .map(|entry| entry["action"].as_str().expect("an action"))
        .collect();
    assert_eq!(
        actions,
        [
            "drafted",
            "moved",
            "publishing",
            "published",
            "attached",
            "withdrawn",
            "restored"
        ]
    );
}

/// Real PDS proof, current signer policy, Wasm and Git. The CLI verifier only
/// has the downloaded proof, an expected signer and the public devnet.
async fn signed_releases(repo: &World<'_>, identity: &common::IdentityWorld) {
    use common::tt::{Answer, Machine, text, tt_binary};
    use sha2::{Digest, Sha256};
    use tartan_atproto::signature::{COLLECTION, block::SignatureBlock};

    let alice = &identity.owner_did;
    let policy = json!({"signatures":{"required":1,"signers":[alice]}});
    let config = CONFIG.replace("settings: {}", &format!("settings: {policy}"));
    let head = repo
        .commit("tartan.cue", &config, "require a publisher")
        .await;
    repo.push("main").await;
    let wait = Instant::now();
    loop {
        let status: Value = repo
            .http
            .get(format!("{}{REPO}/config/status", repo.base))
            .bearer_auth(token())
            .send()
            .await
            .expect("status")
            .json()
            .await
            .expect("applied config");
        if status["applied"]["commit"] == head {
            break;
        }
        assert!(wait.elapsed() < DEADLINE, "{status}");
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }

    let version = json!({"version":"2.0.0"});
    repo.tool("draft", version.clone()).await;
    assert_eq!(repo.refused("publish", version.clone(), true).await, 409);
    assert!(repo.tagged("v2.0.0").await.is_empty());
    let bytes = b"downloaded binary";
    let hash = format!("sha256:{}", hex::encode(Sha256::digest(bytes)));
    repo.tool(
        "attach",
        json!({"name":"app","version":"2.0.0","url":"https://example.com/app","digest":hash}),
    )
    .await;
    let laptop = Machine::on_network(&tt_binary(), identity.devnet.url(), "release-signing");
    let session = common::sign_in_oidc(repo.base, "alice", "/", None)
        .await
        .session();
    let login = laptop
        .login(
            &["login", "--forge", repo.base, "--no-open", "--no-signing"],
            vec![Answer::Forge {
                base: repo.base,
                session: &session,
                approve: true,
            }],
        )
        .await;
    assert!(login.status.success(), "{}", text(&login));
    let consent = laptop
        .login(
            &[
                "login",
                "--signing",
                "--handle",
                "alice.test",
                "--forge",
                repo.base,
                "--no-open",
            ],
            vec![Answer::Follow { extra: "" }],
        )
        .await;
    assert!(consent.status.success(), "{}", text(&consent));
    let save = |args: &[&str], name: &str| {
        let result = laptop.run(args, None);
        assert!(result.status.success(), "{args:?}: {}", text(&result));
        std::fs::write(laptop.cwd.join(name), &result.stdout).expect("save");
        serde_json::from_slice::<Value>(&result.stdout).expect("proof")
    };
    let statement = [
        "release",
        "statement",
        "acme/shipping",
        "2.0.0",
        "--forge",
        repo.base,
    ];
    let sign = ["release", "sign", "draft.json", "--forge", repo.base];
    save(&statement, "draft.json");
    let digest = format!("sha256:{}", hex::encode(Sha256::digest(b"{}")));
    repo.tool("attach",json!({"name":"oci","version":"2.0.0","kind":"image","url":"https://example.com/image","digest":digest})).await;
    let stale = laptop.run(&sign, None);
    assert!(
        !stale.status.success() && text(&stale).contains("changed"),
        "{}",
        text(&stale)
    );
    save(&statement, "draft.json");
    let signed = save(&sign, "signed.json");
    assert_eq!(signed["statement"]["commit"], head);
    assert_eq!(
        signed["signatures"].as_array().expect("signatures").len(),
        1
    );
    let consumer = Machine::on_network(&tt_binary(), identity.devnet.url(), "no-forge");
    std::fs::copy(
        laptop.cwd.join("signed.json"),
        consumer.cwd.join("signed.json"),
    )
    .expect("download proof");
    let file = consumer.cwd.join("artifact");
    std::fs::write(&file, bytes).expect("download");
    let verify = |did: &str| {
        consumer.run(
            &[
                "release",
                "verify",
                "signed.json",
                "--signer",
                did,
                "--repository",
                "acme/shipping",
                "--name",
                "app",
                "--file",
                "artifact",
                "--version",
                "2.0.0",
                "--commit",
                &head,
            ],
            None,
        )
    };
    let result = verify(alice);
    assert!(result.status.success(), "{}", text(&result));
    let image = consumer.run(
        &[
            "release",
            "verify",
            "signed.json",
            "--signer",
            alice,
            "--name",
            "oci",
            "--image-digest",
            &digest,
        ],
        None,
    );
    assert!(image.status.success(), "{}", text(&image));
    let bob = identity.devnet.did("bob.test").await.expect("bob");
    assert!(!verify(&bob).status.success());
    std::fs::write(&file, b"changed").expect("tamper");
    assert!(!verify(alice).status.success());
    std::fs::write(&file, bytes).expect("restore");

    // A deleted record cannot authorize publication, even with a valid stored approval.
    let block = SignatureBlock::parse(
        signed["signatures"][0]
            .as_str()
            .expect("signature")
            .as_bytes(),
        identity.resolver.mode(),
    )
    .expect("signature");
    identity
        .devnet
        .delete_record("alice.test", COLLECTION, block.rkey.as_str(), None)
        .await
        .expect("delete");
    assert!(!verify(alice).status.success());
    assert!((400..500).contains(&repo.refused("publish", version.clone(), true).await));
    assert!(repo.tagged("v2.0.0").await.is_empty());
    let renewed = save(&sign, "signed.json");
    assert_eq!(
        renewed["signatures"].as_array().expect("signatures").len(),
        1
    );
    repo.publishes("2.0.0").await;
    assert_eq!(repo.tagged("v2.0.0").await, head);
    assert_eq!(repo.tool("statement", version).await, renewed);
    let path = format!("{REPO}/extensions/{ID}/render/release");
    let doc = api(repo.http, repo.base, &path, json!({"route":"2.0.0"})).await;
    assert!(doc.to_string().contains("Signed by @alice.test"), "{doc}");
    assert!(!laptop.run(&sign, None).status.success());
    let detach = json!({"version":"2.0.0","name":"app"});
    assert_eq!(repo.refused("detach", detach, true).await, 409);

    repo.git(&["tag", "v2.0.1"]).await;
    repo.push("v2.0.1").await;
    let external = json!({"version":"2.0.1"});
    assert_eq!(repo.refused("draft", external.clone(), true).await, 409);
    assert_eq!(repo.refused("get", external, true).await, 404);
}
