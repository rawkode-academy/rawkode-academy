//! The Mirrors extension through the real stack: one repository copied to three remotes, one per
//! push mode, and refused a remote whose host key nobody gave. The remotes are bare repositories on
//! this machine, reached through a stand-in for `ssh` that checks it was handed the forge's key and
//! a `known_hosts` file, then runs the Git command locally.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use reqwest::Client;
use serde_json::{Value, json};
use tartan::SyncReport;

use super::pulls::World;
use super::{DEADLINE, api, common, run, token};

const ID: &str = "mirrors.tartan.rawkode.academy";
const REPO: &str = "/-/api/tree/acme/copied/-";
/// The remotes, named after how they are pushed to.
const MODES: [&str; 3] = ["fast-forward", "force-with-lease", "force"];
const MAIN: &str = "refs/heads/main";
const FEATURE: &str = "refs/heads/feature";

/// The key the test seals mirror keys with.
pub(super) const SECRETS_KEY: &str = "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=";

/// The host key the forge is told to trust for the test mirror's host.
pub(super) const KNOWN_HOST: &str =
    "localhost ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl";

/// Writes the stand-in for `ssh` into `dir`. It refuses, as a server refusing the key would,
/// unless `-i` names an OpenSSH private key and `UserKnownHostsFile` names the trusted host,
/// and otherwise runs the remote command (`git-receive-pack '<path>'`) here.
pub(super) fn fake_ssh(dir: &Path) -> PathBuf {
    let path = dir.join("fake-ssh");
    std::fs::write(
        &path,
        r#"#!/bin/sh
key=; hosts=; last=
while [ $# -gt 0 ]; do
  case "$1" in
    -i) key="$2"; shift ;;
    -o) case "$2" in UserKnownHostsFile=*) hosts="${2#UserKnownHostsFile=}" ;; esac; shift ;;
    -F|-p|-l) shift ;;
  esac
  last="$1"; shift
done
grep -q "OPENSSH PRIVATE KEY" "$key" || { echo "Permission denied (publickey)." >&2; exit 255; }
grep -q "^localhost ssh-ed25519 " "$hosts" || { echo "Host key verification failed." >&2; exit 255; }
exec sh -c "git ${last#git-}"
"#,
    )
    .expect("write fake ssh");
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    path
}

struct Mirrored<'a> {
    repo: World<'a>,
    dir: PathBuf,
}

impl Mirrored<'_> {
    fn copy(&self, mode: &str) -> String {
        self.dir.join(format!("{mode}.git")).display().to_string()
    }

    /// The commit `name` stands for on a remote, empty when it is not there.
    async fn holds(&self, mode: &str, name: &str) -> String {
        let listed = self
            .repo
            .git(&["ls-remote", "--refs", &self.copy(mode), name])
            .await;
        listed.split('\t').next().unwrap_or_default().to_owned()
    }

    async fn status(&self, mode: &str) -> Value {
        let answer = self.repo.tool("status", json!({})).await;
        answer["mirrors"]
            .as_array()
            .expect("a list")
            .iter()
            .find(|mirror| mirror["name"] == mode)
            .unwrap_or_else(|| panic!("no {mode}: {answer}"))
            .clone()
    }

    /// Waits until no push to a remote is running and its state is `state`.
    async fn becomes(&self, mode: &str, state: &str, done: impl Fn(&Value) -> bool) -> Value {
        let start = Instant::now();
        loop {
            let mirror = self.status(mode).await;
            if mirror["pushing_since"].is_null() && mirror["state"] == state && done(&mirror) {
                return mirror;
            }
            assert!(
                start.elapsed() < DEADLINE * 2,
                "{mode} never {state}: {mirror}"
            );
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }

    /// Waits until a remote holds `commit` at `name`.
    async fn follows(&self, mode: &str, name: &str, commit: &str) {
        let start = Instant::now();
        while self.holds(mode, name).await != commit {
            assert!(
                start.elapsed() < DEADLINE,
                "{mode} never has {name} at {commit:?}: {}",
                self.status(mode).await
            );
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }

    async fn act(&self, action: &str, mode: &str) {
        let path = format!("{REPO}/extensions/{ID}/actions/{action}");
        let body = json!({"payload": {"mirror": mode}});
        api(self.repo.http, self.repo.base, &path, body).await;
    }
}

fn refuses(mirror: &Value, name: &str) -> bool {
    mirror["refused"]
        .as_array()
        .is_some_and(|refs| refs.iter().any(|r| r["ref"] == name))
}

pub(super) async fn mirrors(
    http: &Client,
    base: &str,
    dir: &Path,
    sync: impl AsyncFn(&common::ModuleSource) -> SyncReport,
) {
    let modules = common::ModuleSource::default();
    modules.add_extension_modules();
    let package = common::package("TARTAN_MIRRORS_PACKAGE");
    modules.publish(&package, &package.manifest.raw, None).await;
    let report = sync(&modules).await;
    assert!(
        report.registered.contains(&format!("{ID}@0.2.0")),
        "{report:?}"
    );

    let work = dir.join("copied");
    std::fs::create_dir_all(work.join("cue.mod")).expect("create work directory");
    std::fs::write(work.join("cue.mod/module.cue"), common::PLAIN_MODULE).expect("write");
    let created = api(
        http,
        base,
        "/-/api/tree/acme",
        json!({"kind": "repo", "slug": "copied"}),
    )
    .await;
    let mirrored = Mirrored {
        repo: World {
            extension: ID,
            repo: REPO,
            http,
            base,
            work: &work,
            url: created["clone_url"].as_str().expect("clone URL").to_owned(),
            auth: format!("http.extraHeader=Authorization: Bearer {}", token()),
        },
        dir: dir.join("copies"),
    };
    std::fs::create_dir(&mirrored.dir).expect("create directory");
    let mut remotes = json!({"stranger": {"url": "git@git.stranger.example:acme/copied.git"}});
    let plain = mirrored.copy("plain");
    run(dir, "git", &["init", "--quiet", "--bare", &plain]).await;
    remotes["plain"] = json!({"url": format!("ssh://git@localhost{plain}"), "push": "force"});
    for mode in MODES {
        let copy = mirrored.copy(mode);
        run(dir, "git", &["init", "--quiet", "--bare", &copy]).await;
        remotes[mode] = json!({"url": format!("ssh://git@localhost{copy}"), "push": mode,
            "branches": ["main", "feat*"]});
    }
    let config = format!(
        "package tartan\n\nextensions: {ID:?}: {{\n\tversion: \"0.2.0\"\n\tsettings: mirrors: {remotes}\n}}\n"
    );

    let repo = &mirrored.repo;
    repo.git(&["init", "--quiet", "-b", "main"]).await;
    let first = repo.commit("tartan.cue", &config, "configure").await;
    repo.git(&["tag", "v1"]).await;
    repo.push("main").await;
    repo.push("v1").await;
    repo.installed().await;

    starts_with_a_key(&mirrored, &first).await;
    copies_only_the_branches_named(&mirrored, &first).await;
    follows_a_rebase(&mirrored).await;
    keeps_what_others_pushed(&mirrored, &first).await;
}

/// Nothing is pushed before a mirror has a key, and everything once it has.
async fn starts_with_a_key(mirrored: &Mirrored<'_>, first: &str) {
    let repo = &mirrored.repo;
    let anonymous = repo.refused("status", json!({}), false).await;
    assert!(matches!(anonymous, 401 | 403), "{anonymous}");
    // MCP calls a tool that declares `read` with that right alone, which `status` refuses.
    let tools: Value = repo
        .http
        .get(format!("{}{REPO}/tools", repo.base))
        .bearer_auth(token())
        .send()
        .await
        .expect("answers")
        .json()
        .await
        .expect("tools");
    let status = tools
        .as_array()
        .and_then(|tools| tools.iter().find(|tool| tool["name"] == "status"));
    assert_eq!(status.expect("listed")["access"], "write", "{tools}");
    let mut keys = Vec::new();
    for mode in MODES {
        let mirror = mirrored
            .becomes(mode, "pending", |m| !m["attempted_ms"].is_null())
            .await;
        assert!(mirror["deploy_key"].is_null(), "{mirror}");
        mirrored.act("create_key", mode).await;
        let key = mirrored.status(mode).await["deploy_key"].clone();
        assert!(
            key.as_str().is_some_and(|k| k.starts_with("ssh-ed25519 ")),
            "{key}"
        );
        // Making it again changes nothing.
        mirrored.act("create_key", mode).await;
        assert_eq!(mirrored.status(mode).await["deploy_key"], key);
        assert!(!keys.contains(&key), "each mirror has its own key");
        keys.push(key);
        mirrored.act("push", mode).await;
        // The event of the push that installed Mirrors may have come between and pushed already.
        mirrored.becomes(mode, "synced", |_| true).await;
        assert_eq!(mirrored.holds(mode, MAIN).await, first);
        assert_eq!(mirrored.holds(mode, "refs/tags/v1").await, first);
    }
    mirrored.act("create_key", "stranger").await;
    mirrored.act("push", "stranger").await;
    let stranger = mirrored
        .becomes("stranger", "failed", |m| !m["deploy_key"].is_null())
        .await;
    assert!(
        stranger["detail"]
            .as_str()
            .is_some_and(|d| d.contains("host key")),
        "{stranger}"
    );

    let path = format!("{REPO}/extensions/{ID}/render/mirrors");
    let card = api(repo.http, repo.base, &path, json!({})).await;
    assert!(card.to_string().contains("ssh-ed25519 "), "{card}");
}

/// Without `branches` only main is copied, with the tags on it. What a mirror does not copy is
/// left alone there, even by a forced push.
async fn copies_only_the_branches_named(mirrored: &Mirrored<'_>, first: &str) {
    let repo = &mirrored.repo;
    let theirs = format!("{first}:refs/heads/theirs");
    repo.git(&["push", "--quiet", &mirrored.copy("plain"), &theirs])
        .await;
    repo.git(&["checkout", "--quiet", "-b", "side"]).await;
    repo.commit("side.txt", "side\n", "side").await;
    repo.git(&["tag", "side-1"]).await;
    repo.push("side").await;
    repo.push("side-1").await;
    repo.git(&["checkout", "--quiet", "main"]).await;
    mirrored.act("create_key", "plain").await;
    mirrored.act("push", "plain").await;
    let mirror = mirrored.becomes("plain", "synced", |_| true).await;
    assert_eq!(mirror["branches"], json!(["main"]), "{mirror}");
    for mode in ["plain", "force"] {
        mirrored.act("push", mode).await;
        mirrored.becomes(mode, "synced", |_| true).await;
        assert_eq!(mirrored.holds(mode, MAIN).await, first, "{mode}");
        assert_eq!(mirrored.holds(mode, "refs/tags/v1").await, first, "{mode}");
        for unnamed in ["refs/heads/side", "refs/tags/side-1"] {
            assert_eq!(mirrored.holds(mode, unnamed).await, "", "{mode} {unnamed}");
        }
    }
    assert_eq!(mirrored.holds("plain", "refs/heads/theirs").await, first);
}

/// A push reaches every mirror by itself. A rewritten branch reaches those that force.
async fn follows_a_rebase(mirrored: &Mirrored<'_>) {
    let repo = &mirrored.repo;
    repo.git(&["checkout", "--quiet", "-b", "feature"]).await;
    let before = repo.commit("a.txt", "a\n", "a").await;
    repo.push("feature").await;
    for mode in MODES {
        mirrored.follows(mode, FEATURE, &before).await;
        // The answer tells which commit the mirror has, which the next lease needs.
        mirrored.becomes(mode, "synced", |_| true).await;
    }
    repo.git(&["commit", "--quiet", "--amend", "-m", "a, rewritten"])
        .await;
    let after = repo.git(&["rev-parse", "HEAD"]).await;
    repo.push("+feature").await;
    for mode in ["force-with-lease", "force"] {
        mirrored.follows(mode, FEATURE, &after).await;
        mirrored.becomes(mode, "synced", |_| true).await;
    }
    let mirror = mirrored
        .becomes("fast-forward", "diverged", |m| refuses(m, FEATURE))
        .await;
    assert_eq!(mirror["refused"][0]["code"], "non_fast_forward", "{mirror}");
    assert_eq!(mirrored.holds("fast-forward", FEATURE).await, before);
}

/// A commit pushed to the mirror survives, unless the mirror is an exact copy.
async fn keeps_what_others_pushed(mirrored: &Mirrored<'_>, first: &str) {
    let repo = &mirrored.repo;
    repo.git(&["checkout", "--quiet", "main"]).await;
    let direct = repo.commit("direct.txt", "only there\n", "direct").await;
    for mode in MODES {
        repo.git(&["push", "--quiet", &mirrored.copy(mode), "main"])
            .await;
    }
    repo.git(&["reset", "--quiet", "--hard", first]).await;
    let ours = repo.commit("b.txt", "b\n", "b").await;
    repo.push("main").await;
    repo.push(":feature").await;

    mirrored.follows("force", MAIN, &ours).await;
    for mode in ["force-with-lease", "force"] {
        mirrored.follows(mode, FEATURE, "").await;
    }
    mirrored.becomes("force", "synced", |_| true).await;
    for mode in ["fast-forward", "force-with-lease"] {
        mirrored
            .becomes(mode, "diverged", |m| refuses(m, MAIN))
            .await;
        assert_eq!(mirrored.holds(mode, MAIN).await, direct, "{mode}");
    }
    assert_ne!(mirrored.holds("fast-forward", FEATURE).await, "");
}
