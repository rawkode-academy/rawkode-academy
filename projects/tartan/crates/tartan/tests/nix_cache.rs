//! A repository's Nix cache, with Nix itself: it pushes a package to the forge, and another store
//! fetches it and accepts the forge's signature.
//!
//! Needs `RIVET_ENGINE_BINARY_PATH`, `TARTAN_NIX_CACHE_PACKAGE`, `TARTAN_MODULE_SOURCE`,
//! `CUE_BIN` and `nix` (see `scripts/e2e.sh`).

mod common;

use std::path::{Path, PathBuf};

use common::{Forge, package};
use reqwest::{Method, StatusCode};
use serde_json::json;
use tartan_extensions::files::{sha256, to_nix32};
use tokio::process::Command;

const EXTENSION: &str = "nix-cache.tartan.rawkode.academy";
const PUBLIC: &str = "acme/web";
const PRIVATE: &str = "acme/secret";

fn config(rest: &str) -> String {
    format!("package tartan\n{rest}\nextensions: {EXTENSION:?}: version: \"0.2.0\"\n")
}

struct World {
    forge: Forge,
    http: reqwest::Client,
    dir: tempfile::TempDir,
}

impl World {
    fn url(&self, repo: &str, path: &str) -> String {
        format!("{}/-/nix/{repo}/{path}", self.forge.base)
    }

    /// A request, with the owner's token as Nix sends it when `signed_in`.
    async fn send(
        &self,
        (method, repo, path): (Method, &str, &str),
        signed_in: bool,
        body: impl Into<reqwest::Body>,
    ) -> reqwest::Response {
        let mut request = self.http.request(method, self.url(repo, path)).body(body);
        if signed_in {
            request = request.basic_auth("tartan", Some(&self.forge.token));
        }
        request.send().await.expect("the gateway answers")
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    /// Runs nix on this machine, with the owner's token in its netrc when `signed_in`, and
    /// answers what it printed.
    async fn nix(&self, args: &[&str], signed_in: bool) -> Result<String, String> {
        self.nix_on("this", args, signed_in).await
    }

    /// Runs nix as `machine`, which remembers descriptions apart from the others: one that
    /// pushes keeps its own, unsigned.
    async fn nix_on(
        &self,
        machine: &str,
        args: &[&str],
        signed_in: bool,
    ) -> Result<String, String> {
        let netrc = self.path(if signed_in { "netrc" } else { "no-netrc" });
        let settings = format!(
            "experimental-features = nix-command\nbuild-users-group =\nsandbox = false\n\
             netrc-file = {}\nsubstituters =\nnarinfo-cache-negative-ttl = 0\n",
            netrc.display()
        );
        let output = Command::new("nix")
            .args(args)
            .env("NIX_CONFIG", settings)
            .env("XDG_CACHE_HOME", self.path(&format!("{machine}-cache")))
            .output()
            .await
            .expect("nix runs");
        if output.status.success() {
            Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
        } else {
            Err(String::from_utf8_lossy(&output.stderr).into_owned())
        }
    }

    /// Fetches `path` from `repo`'s cache into the new store `store`.
    async fn fetch(
        &self,
        (repo, path): (&str, &str),
        store: &str,
        (key, signed_in): (Option<&str>, bool),
    ) -> Result<PathBuf, String> {
        let root = self.path(store);
        let to = format!("local?root={}", root.display());
        let from = self.url(repo, "");
        let from = from.trim_end_matches('/');
        let mut args = vec!["copy", "--from", from, "--to", &to, path];
        if let Some(key) = key {
            args.extend(["--option", "trusted-public-keys", key]);
        }
        self.nix_on(store, &args, signed_in).await?;
        Ok(root.join(path.trim_start_matches('/')))
    }
}

/// A package made on the spot, from a script run by `/bin/sh`.
async fn build(world: &World, name: &str, script: &str) -> String {
    let expression = format!(
        "derivation {{ name = {name:?}; system = builtins.currentSystem; builder = \"/bin/sh\"; \
         PATH = \"/usr/bin:/bin\"; args = [ \"-c\" {script:?} ]; }}"
    );
    let args = [
        "build",
        "--impure",
        "--no-link",
        "--print-out-paths",
        "--expr",
        &expression,
    ];
    world.nix(&args, false).await.expect("builds")
}

fn hash_part(path: &str) -> &str {
    &path["/nix/store/".len()..][..32]
}

fn read(path: &Path) -> Vec<u8> {
    std::fs::read(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs nix, TARTAN_NIX_CACHE_PACKAGE, the module source and a Rivet engine; run scripts/e2e.sh"]
async fn nix_pushes_packages_and_fetches_them_signed() {
    let forge = Forge::start("nix-cache").await;
    let extension = package("TARTAN_NIX_CACHE_PACKAGE");
    forge.publish(&extension, &extension.manifest.raw).await;
    forge
        .ok("/-/api/tree", json!({"kind": "group", "slug": "acme"}))
        .await;
    for slug in ["web", "secret", "plain"] {
        let body = json!({"kind": "repo", "slug": slug});
        forge.ok("/-/api/tree/acme", body).await;
    }
    let builds =
        format!("private: true\nextensions: {EXTENSION:?}: settings: push: branches: [\"main\"]");
    forge.push_config(PUBLIC, Some(&config(""))).await;
    forge.push_config(PRIVATE, Some(&config(&builds))).await;
    for repo in [PUBLIC, PRIVATE] {
        forge
            .until_installed(repo, &[&format!("{EXTENSION}@0.2.0")])
            .await;
    }
    let host = forge.base.trim_start_matches("http://").to_owned();
    let http = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .expect("client");
    let world = World {
        http,
        dir: tempfile::tempdir().expect("a directory"),
        forge,
    };
    let machine = host.split(':').next().unwrap_or_default();
    let netrc = format!(
        "machine {machine}\nlogin tartan\npassword {}\n",
        world.forge.token
    );
    std::fs::write(world.path("netrc"), netrc).expect("netrc");
    std::fs::write(world.path("no-netrc"), "").expect("netrc");

    // What the cache is, and where it sends a client for a package that it doesn't have.
    let info = world
        .send((Method::GET, PUBLIC, "nix-cache-info"), false, "")
        .await;
    assert_eq!(info.status(), StatusCode::OK);
    assert!(
        info.text()
            .await
            .expect("text")
            .starts_with("StoreDir: /nix/store\n")
    );
    let key = world
        .send((Method::GET, PUBLIC, "public-key"), false, "")
        .await;
    let key = key.text().await.expect("text").trim().to_owned();
    let named = format!("{}/{PUBLIC}-1:", host.replace(':', "-"));
    assert!(key.starts_with(&named), "{key}");
    let absent = format!("{}.narinfo", "0".repeat(32));
    for method in [Method::GET, Method::HEAD] {
        let away = world.send((method, PUBLIC, &absent), false, "").await;
        assert_eq!(away.status(), StatusCode::TEMPORARY_REDIRECT);
        let location = away.headers()["location"].to_str().expect("text");
        assert_eq!(location, format!("https://cache.nixos.org/{absent}"));
    }
    // Everything else is not found, also in a repository without a cache.
    for (repo, path) in [
        (PUBLIC, "log/x.drv"),
        (PUBLIC, "nar/x.nar.zst"),
        ("acme/plain", &absent),
    ] {
        let nothing = world.send((Method::GET, repo, path), false, "").await;
        assert_eq!(nothing.status(), StatusCode::NOT_FOUND, "{repo} {path}");
    }

    // The five-minute tokens of `tt` open the one repository they were made for. The session behind
    // them, which administers the forge, is refused.
    let session = common::cli_session(&world.forge, &world.forge.identity.owner).await;
    let mut secrets = vec![session.clone()];
    for repo in [PRIVATE, PUBLIC] {
        let clone = format!("{}/{repo}.git", world.forge.base);
        let (status, answer) =
            common::git_token(&world.forge.base, &session, &clone, "repo:read").await;
        assert_eq!(status, 200, "{answer}");
        let secret = answer["access_token"].as_str().expect("a token");
        secrets.push(secret.to_owned());
    }
    let mut answers = Vec::new();
    for method in [Method::GET, Method::PUT] {
        for secret in &secrets {
            let answer = world
                .http
                .request(method.clone(), world.url(PRIVATE, &absent))
                .basic_auth("tartan", Some(secret))
                .send()
                .await
                .expect("the gateway answers");
            answers.push(answer.status().as_u16());
        }
    }
    // Reading with the session, the right token and another repository's; then writing.
    assert_eq!(answers, [401, 307, 403, 401, 403, 403]);

    // Two packages, one of which refers to the other and is too large to keep in memory.
    let nonce = world.forge.forge_id.clone();
    let small = build(&world, "small", &format!("echo {nonce} > $out")).await;
    let script =
        format!("mkdir $out; echo {small} > $out/needs; head -c 12000000 /dev/urandom > $out/data");
    let large = {
        // A plain string of the path would not make it a dependency, so it is named as one.
        let expression = format!(
            "derivation {{ name = \"large\"; system = builtins.currentSystem; builder = \"/bin/sh\"; \
             PATH = \"/usr/bin:/bin\"; needs = builtins.storePath {small}; args = [ \"-c\" {script:?} ]; }}"
        );
        let args = [
            "build",
            "--impure",
            "--no-link",
            "--print-out-paths",
            "--expr",
            &expression,
        ];
        world.nix(&args, false).await.expect("builds")
    };

    // Pushing takes a credential.
    let to = world.url(PUBLIC, "");
    let to = to.trim_end_matches('/');
    let refused = world.nix(&["copy", "--to", to, &large], false).await;
    assert!(refused.expect_err("refused").contains("401"));
    let zstd = format!("{to}?compression=zstd");
    let pushed = world.nix(&["copy", "--to", &zstd, &large], true).await;
    pushed.expect("pushes");

    // Another store takes both, once it trusts the key.
    let untrusted = world.fetch((PUBLIC, &large), "wary", (None, false)).await;
    assert!(untrusted.expect_err("refused").contains("signature"));
    let fetched = world
        .fetch((PUBLIC, &large), "one", (Some(&key), false))
        .await
        .expect("fetches");
    assert_eq!(
        read(&fetched.join("data")),
        read(&Path::new(&large).join("data"))
    );
    let needed = world.path("one").join(small.trim_start_matches('/'));
    assert_eq!(read(&needed), read(Path::new(&small)));

    // The first description stays, and one that isn't so is refused.
    let narinfo = format!("{}.narinfo", hash_part(&small));
    let read_narinfo = async || {
        let found = world.send((Method::GET, PUBLIC, &narinfo), false, "").await;
        assert_eq!(found.status(), StatusCode::OK);
        found.text().await.expect("text")
    };
    let first = read_narinfo().await;
    assert!(first.contains(&format!("\nSig: {named}")), "{first}");
    let without = |field: &str| {
        let lines = first.lines().filter(|line| !line.starts_with(field));
        lines.map(|line| format!("{line}\n")).collect::<String>()
    };
    let again = without("Deriver:");
    assert_ne!(again, first);
    let kept = world
        .send((Method::PUT, PUBLIC, &narinfo), true, again)
        .await;
    assert_eq!(kept.status(), StatusCode::OK);
    assert_eq!(read_narinfo().await, first);
    let wrong = first.replace("NarSize: ", "NarSize: 1");
    let wrong = world
        .send((Method::PUT, PUBLIC, &narinfo), true, wrong)
        .await;
    assert_eq!(wrong.status(), StatusCode::BAD_REQUEST);
    assert!(wrong.text().await.expect("text").contains("NarSize"));

    // A file goes only by its own digest, and its description only after it.
    let name = format!("nar/{}.nar", to_nix32(&sha256(b"right")));
    let other = world
        .send((Method::PUT, PUBLIC, &name), true, "wrong")
        .await;
    assert_eq!(other.status(), StatusCode::BAD_REQUEST);
    let early = world
        .send(
            (Method::PUT, PUBLIC, &narinfo),
            true,
            format!("URL: {name}\n"),
        )
        .await;
    assert_eq!(early.status(), StatusCode::BAD_REQUEST);
    let anonymous = world
        .send((Method::PUT, PUBLIC, &name), false, "right")
        .await;
    assert_eq!(anonymous.status(), StatusCode::UNAUTHORIZED);
    let right = world
        .send((Method::PUT, PUBLIC, &name), true, "right")
        .await;
    assert_eq!(right.status(), StatusCode::CREATED);
    let fixed = world
        .send((Method::PUT, PUBLIC, "nix-cache-info"), true, "")
        .await;
    assert_eq!(fixed.status(), StatusCode::METHOD_NOT_ALLOWED);

    // Repositories share nothing, and a private one's cache takes a credential.
    let to = world.url(PRIVATE, "");
    let to = to.trim_end_matches('/');
    for path in ["nix-cache-info", "public-key", &narinfo] {
        let hidden = world.send((Method::GET, PRIVATE, path), false, "").await;
        assert_eq!(hidden.status(), StatusCode::UNAUTHORIZED, "{path}");
        assert_eq!(
            hidden.headers()["www-authenticate"],
            "Basic realm=\"Tartan\""
        );
    }
    let missing = world
        .send((Method::HEAD, PRIVATE, &narinfo), true, "")
        .await;
    assert_eq!(missing.status(), StatusCode::TEMPORARY_REDIRECT);
    world
        .nix(&["copy", "--to", to, &small], true)
        .await
        .expect("pushes");
    let own = world
        .send((Method::GET, PRIVATE, "public-key"), true, "")
        .await;
    let own = own.text().await.expect("text").trim().to_owned();
    assert_ne!(own.split(':').next_back(), key.split(':').next_back());
    let locked = world
        .fetch((PRIVATE, &small), "two", (Some(&own), false))
        .await;
    assert!(locked.is_err());
    world
        .fetch((PRIVATE, &small), "two", (Some(&own), true))
        .await
        .expect("fetches");

    builds_push_from_the_branches_named(&world, &large).await;
    world.forge.stop().await;
}

/// Every build of a repository reads its cache. Only those of the branches its settings name push.
async fn builds_push_from_the_branches_named(world: &World, package: &str) {
    let signer = common::job_signer(&world.forge.base, world.forge.clock.clone());
    let token = async |(repo, ref_name): (&str, &str), audience: &str| {
        let (_, node) = world.forge.get(&format!("/-/api/tree/{repo}")).await;
        let job = tartan_forge::JobIdentity {
            repository: repo.to_owned(),
            repository_id: node["id"].as_str().expect("an id").to_owned(),
            project: "web".to_owned(),
            project_root: ".".to_owned(),
            pipeline: "nix".to_owned(),
            ref_name: ref_name.to_owned(),
            sha: "a".repeat(40),
            environment: None,
            event: "push".to_owned(),
            run_id: "run_1".to_owned(),
            attempt_id: "att_1".to_owned(),
        };
        let audience = format!("{}/-/nix/{audience}", world.forge.base);
        signer.sign(&job, &audience).expect("signs").token
    };
    let main = token((PRIVATE, "refs/heads/main"), PRIVATE).await;
    let topic = token((PRIVATE, "refs/heads/topic"), PRIVATE).await;
    let tag = token((PRIVATE, "refs/tags/main"), PRIVATE).await;
    let elsewhere = token((PRIVATE, "refs/heads/main"), PUBLIC).await;
    let stranger = token((PUBLIC, "refs/heads/main"), PRIVATE).await;
    let unnamed = token((PUBLIC, "refs/heads/main"), PUBLIC).await;
    let name = format!("nar/{}.nar", to_nix32(&sha256(b"built")));
    for (repo, secret, reads, stores) in [
        (PRIVATE, &topic, 200, 403),
        (PRIVATE, &tag, 200, 403),
        (PRIVATE, &elsewhere, 401, 401),
        (PRIVATE, &stranger, 401, 401),
        (PUBLIC, &unnamed, 200, 403),
        (PRIVATE, &main, 200, 201),
    ] {
        let ask = async |method: Method, path: &str| {
            let request = world.http.request(method, world.url(repo, path));
            let request = request.basic_auth("tartan", Some(secret)).body("built");
            request.send().await.expect("answers").status().as_u16()
        };
        let got = (
            ask(Method::GET, "nix-cache-info").await,
            ask(Method::PUT, &name).await,
        );
        assert_eq!(got, (reads, stores), "{repo}");
    }

    // Nix itself, with the build's token as its password.
    let machine = world.forge.base.trim_start_matches("http://");
    let machine = machine.split(':').next().unwrap_or_default();
    let netrc = format!("machine {machine}\nlogin tartan\npassword {main}\n");
    std::fs::write(world.path("netrc"), netrc).expect("netrc");
    let to = world.url(PRIVATE, "");
    let pushed = world
        .nix(&["copy", "--to", to.trim_end_matches('/'), package], true)
        .await;
    pushed.expect("pushes");
    let narinfo = format!("{}.narinfo", hash_part(package));
    let stored = world
        .http
        .get(world.url(PRIVATE, &narinfo))
        .basic_auth("tartan", Some(&main))
        .send()
        .await
        .expect("answers");
    assert_eq!(stored.status(), StatusCode::OK);
}
