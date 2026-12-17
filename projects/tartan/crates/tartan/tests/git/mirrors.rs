//! Push mirrors through the real stack: a repository whose `tartan.cue` lists a mirror is
//! copied to it after every push. The mirror is another repository of the same forge, reached
//! through the gateway with the deployment's `test` credential.

use std::path::Path;
use std::time::{Duration, Instant};

use reqwest::Client;
use serde_json::{Value, json};

use super::{DEADLINE, api, common, run, token};

/// The deployment's credential the test mirror pushes with.
pub(super) const CREDENTIAL: &str = "test";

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
async fn remote(work: &Path, url: &str, auth: &str) -> Vec<(String, String)> {
    run(work, "git", &["-c", auth, "ls-remote", "--refs", url])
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
    let mut urls = Vec::new();
    for slug in ["mirrored", "copy"] {
        let created = api(
            http,
            base,
            "/-/api/tree/acme",
            json!({"kind": "repo", "slug": slug}),
        )
        .await;
        urls.push(created["clone_url"].as_str().expect("clone URL").to_owned());
    }
    let (source, copy) = (urls[0].clone(), urls[1].clone());
    let git = async |args: &[&str]| run(&work, "git", args).await;
    git(&["init", "--quiet", "-b", "main"]).await;
    std::fs::create_dir(work.join("cue.mod")).expect("create module");
    std::fs::write(work.join("cue.mod/module.cue"), common::repository_module()).expect("module");
    std::fs::write(
        work.join("tartan.cue"),
        format!(
            "package tartan\n\nmirrors: copy: {{\n\turl: {copy:?}\n\tcredential: {CREDENTIAL:?}\n}}\n"
        ),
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
    assert_eq!(mirror["url"], copy.as_str(), "{mirror}");
    let refs = remote(&work, &copy, &auth).await;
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
    while !remote(&work, &copy, &auth)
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
    while !remote(&work, &copy, &auth)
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
    git(&["-c", &auth, "push", "--quiet", &copy, "main"]).await;
    git(&["reset", "--quiet", "--hard", &first]).await;
    std::fs::write(work.join("b.txt"), "b\n").expect("write");
    git(&["add", "."]).await;
    git(&["commit", "--quiet", "-m", "b"]).await;
    git(&["-c", &auth, "push", "--quiet", &source, "main", ":feature"]).await;
    let mirror = until(http, base, "main diverges", |m| m["state"] == "diverged").await;
    assert_eq!(mirror["rejected"][0]["ref"], "refs/heads/main", "{mirror}");
    let refs = remote(&work, &copy, &auth).await;
    assert!(
        refs.contains(&("refs/heads/main".into(), direct)),
        "{refs:?}"
    );
    assert!(
        !refs.iter().any(|(name, _)| name == "refs/heads/feature"),
        "{refs:?}"
    );
}
