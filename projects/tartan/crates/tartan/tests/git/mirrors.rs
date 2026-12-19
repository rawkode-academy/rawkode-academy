//! Push mirrors through the real stack: a repository whose `tartan.cue` lists a mirror gets an
//! SSH key from the forge and is copied to the mirror after every push. The mirror is a bare
//! repository on this machine, reached through a stand-in for `ssh` that checks it was handed
//! the forge's key and a `known_hosts` file, then runs the Git command locally.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use reqwest::Client;
use serde_json::{Value, json};

use super::{DEADLINE, api, common, run, token};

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

async fn status(http: &Client, base: &str) -> Value {
    http.get(format!("{base}/-/api/tree/acme/mirrored/-/mirrors"))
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

/// Waits until the mirror's last run satisfies `done`.
async fn until(http: &Client, base: &str, what: &str, done: impl Fn(&Value) -> bool) -> Value {
    let start = Instant::now();
    loop {
        let listed = status(http, base).await;
        if let Some(mirror) = listed.get(0).filter(|m| done(m)) {
            return mirror.clone();
        }
        assert!(start.elapsed() < DEADLINE * 2, "{what}: {listed}");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

/// The mirror's branches and tags.
async fn remote(work: &Path, copy: &Path) -> Vec<(String, String)> {
    run(
        work,
        "git",
        &["ls-remote", "--refs", &copy.display().to_string()],
    )
    .await
    .lines()
    .filter_map(|line| line.split_once('\t'))
    .map(|(sha, name)| (name.to_owned(), sha.to_owned()))
    .collect()
}

pub(super) async fn mirrors(http: &Client, base: &str, dir: &Path) {
    let work = dir.join("mirrors");
    std::fs::create_dir(&work).expect("create work tree");
    let auth = format!("http.extraHeader=Authorization: Bearer {}", token());
    let created = api(
        http,
        base,
        "/-/api/tree/acme",
        json!({"kind": "repo", "slug": "mirrored"}),
    )
    .await;
    let source = created["clone_url"].as_str().expect("clone URL").to_owned();
    let copy = dir.join("copy.git");
    run(
        dir,
        "git",
        &["init", "--quiet", "--bare", &copy.display().to_string()],
    )
    .await;
    let copy_path = copy.display().to_string();
    let url = format!("ssh://git@localhost{copy_path}");
    let git = async |args: &[&str]| run(&work, "git", args).await;
    git(&["init", "--quiet", "-b", "main"]).await;
    std::fs::create_dir(work.join("cue.mod")).expect("create module");
    std::fs::write(work.join("cue.mod/module.cue"), common::repository_module()).expect("module");
    std::fs::write(
        work.join("tartan.cue"),
        format!("package tartan\n\nmirrors: copy: url: {url:?}\n"),
    )
    .expect("write configuration");
    git(&["add", "."]).await;
    git(&["commit", "--quiet", "-m", "mirror to copy"]).await;
    git(&["tag", "v1"]).await;
    let first = git(&["rev-parse", "HEAD"]).await;
    // The push that configures the mirror is mirrored once the configuration applies.
    git(&["-c", &auth, "push", "--quiet", &source, "main", "v1"]).await;
    let mirror = until(http, base, "the first push is mirrored", |m| {
        m["state"] == "synced" && m["updated"] == 2
    })
    .await;
    assert_eq!(mirror["url"], url.as_str(), "{mirror}");
    assert!(
        mirror["public_key"]
            .as_str()
            .is_some_and(|key| key.starts_with("ssh-ed25519 ")),
        "{mirror}"
    );
    // Explicit key provisioning is idempotent for configured mirrors and 404 for unknown names.
    let provisioned: Value = http
        .post(format!(
            "{base}/-/api/tree/acme/mirrored/-/mirrors/copy/key"
        ))
        .bearer_auth(token())
        .send()
        .await
        .expect("gateway answers")
        .error_for_status()
        .expect("success")
        .json()
        .await
        .expect("json");
    assert_eq!(provisioned["public_key"], mirror["public_key"]);
    let missing = http
        .post(format!(
            "{base}/-/api/tree/acme/mirrored/-/mirrors/missing/key"
        ))
        .bearer_auth(token())
        .send()
        .await
        .expect("gateway answers");
    assert_eq!(missing.status().as_u16(), 404);
    let refs = remote(&work, &copy).await;
    assert!(
        refs.contains(&("refs/heads/main".into(), first.clone())),
        "{refs:?}"
    );
    assert!(
        refs.iter().any(|(name, _)| name == "refs/tags/v1"),
        "{refs:?}"
    );

    // A new branch, then a rewrite of it: the mirror follows, from the commit it had.
    git(&["checkout", "--quiet", "-b", "feature"]).await;
    std::fs::write(work.join("a.txt"), "a\n").expect("write");
    git(&["add", "."]).await;
    git(&["commit", "--quiet", "-m", "a"]).await;
    git(&["-c", &auth, "push", "--quiet", &source, "feature"]).await;
    let a = git(&["rev-parse", "HEAD"]).await;
    until(http, base, "the new branch is mirrored", |m| {
        m["state"] == "synced"
    })
    .await;
    let start = Instant::now();
    while !remote(&work, &copy)
        .await
        .contains(&("refs/heads/feature".into(), a.clone()))
    {
        assert!(start.elapsed() < DEADLINE, "feature reaches the mirror");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    git(&["commit", "--quiet", "--amend", "-m", "a, rewritten"]).await;
    let rewritten = git(&["rev-parse", "HEAD"]).await;
    git(&[
        "-c", &auth, "push", "--quiet", "--force", &source, "feature",
    ])
    .await;
    let start = Instant::now();
    while !remote(&work, &copy)
        .await
        .contains(&("refs/heads/feature".into(), rewritten.clone()))
    {
        assert!(start.elapsed() < DEADLINE, "the rewrite reaches the mirror");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }

    // A commit pushed to the mirror directly is kept: main is reported as diverged, while the
    // branch deleted here is deleted there.
    git(&["checkout", "--quiet", "main"]).await;
    std::fs::write(work.join("direct.txt"), "only on the mirror\n").expect("write");
    git(&["add", "."]).await;
    git(&["commit", "--quiet", "-m", "direct"]).await;
    let direct = git(&["rev-parse", "HEAD"]).await;
    git(&["push", "--quiet", &copy_path, "main"]).await;
    git(&["reset", "--quiet", "--hard", &first]).await;
    std::fs::write(work.join("b.txt"), "b\n").expect("write");
    git(&["add", "."]).await;
    git(&["commit", "--quiet", "-m", "b"]).await;
    git(&["-c", &auth, "push", "--quiet", &source, "main", ":feature"]).await;
    let mirror = until(http, base, "main diverges", |m| m["state"] == "diverged").await;
    assert_eq!(mirror["rejected"][0]["ref"], "refs/heads/main", "{mirror}");
    let refs = remote(&work, &copy).await;
    assert!(
        refs.contains(&("refs/heads/main".into(), direct)),
        "{refs:?}"
    );
    assert!(
        !refs.iter().any(|(name, _)| name == "refs/heads/feature"),
        "{refs:?}"
    );
}
