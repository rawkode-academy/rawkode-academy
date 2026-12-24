//! Plain `git` with the sign-in of `tt login`, driven by the real `git` and `tt`: `tt` as Git's
//! credential helper, and `tt allow-main` for a protected `main`.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

use super::common::tt::{Answer, Machine, answer_allow_main, text, tt_binary};
use super::common::{browser, git_token};

const REPO: &str = "acme/proposals";

fn git(machine: &Machine, args: &[&str]) -> (bool, String) {
    let output = Command::new("git")
        .env_clear()
        .envs(machine.envs())
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_AUTHOR_NAME", "Alice")
        .env("GIT_AUTHOR_EMAIL", "alice@example.com")
        .env("GIT_COMMITTER_NAME", "Alice")
        .env("GIT_COMMITTER_EMAIL", "alice@example.com")
        .args(args)
        .current_dir(&machine.cwd)
        .output()
        .expect("run git");
    (output.status.success(), text(&output))
}

fn works(machine: &Machine, args: &[&str]) -> String {
    let (ok, said) = git(machine, args);
    assert!(ok, "git {args:?}: {said}");
    said
}

fn is_refused(machine: &Machine, args: &[&str], why: &str) {
    let (ok, said) = git(machine, args);
    assert!(!ok && said.contains(why), "git {args:?}: {said}");
}

fn files(dir: &Path) -> Vec<PathBuf> {
    let entries = std::fs::read_dir(dir).expect("read a directory");
    entries
        .flat_map(|entry| {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                files(&path)
            } else {
                vec![path]
            }
        })
        .collect()
}

/// The CLI session `tt` stored on `machine`.
fn stored_session(machine: &Machine) -> String {
    files(&machine.home.path().join("state/tt/credentials"))
        .iter()
        .filter_map(|file| std::fs::read_to_string(file).ok())
        .find_map(|text| {
            let stored: Value = serde_json::from_str(&text).ok()?;
            stored["secret"].as_str().map(str::to_owned)
        })
        .expect("a stored CLI session")
}

async fn advertises(url: &str, service: &str, secret: &str) -> reqwest::Response {
    browser()
        .get(format!("{url}/info/refs?service={service}"))
        .basic_auth("tt", Some(secret))
        .send()
        .await
        .expect("answers")
}

pub(super) async fn sign_in(base: &str, devnet: &str, alice: &str, bob: &str) {
    let tt = tt_binary();
    let url = format!("{base}/{REPO}.git");
    let bare = format!("{base}/{REPO}");
    let mut laptop = Machine::on_network(&tt, devnet, "git-sign-in");
    let helper = format!("credential.{base}.helper");

    // A helper for every site, which would keep what it is given, is left out for the forge.
    let kept = laptop.home.path().join("kept");
    let store = format!("store --file={}", kept.display());
    works(
        &laptop,
        &["config", "--global", "credential.helper", &store],
    );
    let login = ["login", "--forge", base, "--no-open", "--no-signing"];
    let approve = || {
        vec![Answer::Forge {
            base,
            session: alice,
            approve: true,
        }]
    };
    for _ in 0..2 {
        let output = laptop.login(&login, approve()).await;
        assert!(output.status.success(), "{}", text(&output));
    }
    let set = works(&laptop, &["config", "--global", "--get-all", &helper]);
    assert_eq!(set.matches("git credential").count(), 1, "{set}");

    // Clone, fetch and push a branch, with nothing but the sign-in, at both addresses. The
    // rest of the test keeps the one without `.git`.
    works(&laptop, &["clone", "--quiet", &bare, "proposals"]);
    laptop.cwd = laptop.home.path().join("proposals");
    std::fs::write(laptop.cwd.join("sign-in.txt"), "one\n").expect("write");
    works(&laptop, &["add", "."]);
    works(&laptop, &["commit", "--quiet", "-m", "with the sign-in"]);
    for remote in ["origin", &url] {
        works(&laptop, &["push", "--quiet", remote, "main:signed-in"]);
        works(&laptop, &["fetch", "--quiet", remote]);
        works(&laptop, &["push", "--quiet", remote, ":signed-in"]);
    }

    // HEAD comes first and names the default branch: Nix reads only the first line.
    for version in ["protocol.version=0", "protocol.version=2"] {
        let refs = works(&laptop, &["-c", version, "ls-remote", "--symref", "origin"]);
        let first = "stdout:\nref: refs/heads/main\tHEAD\n";
        assert!(refs.contains(first), "{version}: {refs}");
    }

    // A protected main takes the owner's click, which can also be no.
    let push = ["push", "--quiet", "origin", "main"];
    is_refused(&laptop, &push, "tt allow-main");
    let ask = ["allow-main", "--no-open"];
    let answer = |allow| {
        vec![Answer::AllowMain {
            base,
            session: alice,
            allow,
        }]
    };
    let denied = laptop.login(&ask, answer(false)).await;
    assert!(!denied.status.success(), "{}", text(&denied));
    is_refused(&laptop, &push, "tt allow-main");
    let allowed = laptop.login(&ask, answer(true)).await;
    assert!(allowed.status.success(), "{}", text(&allowed));
    assert!(text(&allowed).contains(REPO), "{}", text(&allowed));
    works(&laptop, &push);

    // Nothing that Git was given is on disk.
    assert!(!kept.exists(), "another helper kept the token");
    for file in files(laptop.home.path()) {
        let bytes = std::fs::read(&file).unwrap_or_default();
        let found = bytes.windows(11).any(|window| window == b"tartan_git_");
        assert!(!found, "a Git token is in {}", file.display());
    }

    // The CLI session itself is no Git credential, and the challenge names the scope.
    let session = stored_session(&laptop);
    let refused = advertises(&url, "git-receive-pack", &session).await;
    assert_eq!(refused.status(), 401);
    let challenges: Vec<_> = refused
        .headers()
        .get_all("www-authenticate")
        .iter()
        .collect();
    assert_eq!(challenges[0], "Basic realm=\"Tartan\"");
    assert_eq!(
        challenges[1],
        "Bearer realm=\"Tartan\", scope=\"repo:read repo:write\""
    );

    // A token reads or writes one repository, and is no credential for anything else.
    let (status, read) = git_token(base, &session, &url, "repo:read").await;
    assert_eq!((status, &read["expires_in"]), (200, &300.into()), "{read}");
    let read = read["access_token"].as_str().expect("a token");
    let (status, same) = git_token(base, &session, &bare, "repo:read").await;
    assert_eq!(status, 200, "{same}");
    let same = same["access_token"].as_str().expect("a token");
    for (token, end) in [(read, ".git"), (read, ""), (same, ".git"), (same, "")] {
        for (repo, service, status) in [
            (REPO, "git-upload-pack", 200),
            (REPO, "git-receive-pack", 403),
            ("acme/platform/api", "git-upload-pack", 403),
        ] {
            let url = format!("{base}/{repo}{end}");
            let answer = advertises(&url, service, token).await;
            assert_eq!(answer.status(), status, "{url} {service}");
        }
    }
    let me = browser().get(format!("{base}/-/api/me")).bearer_auth(read);
    let me: Value = me
        .send()
        .await
        .expect("answers")
        .json()
        .await
        .expect("json");
    assert!(me["account"].is_null(), "{me}");
    for wrong in ["https://elsewhere.example/acme/proposals.git", base] {
        let (status, answer) = git_token(base, &session, wrong, "repo:read").await;
        assert_eq!((status, &answer["error"]), (400, &"invalid_target".into()));
    }

    // Only the owner who asked answers a request, in a browser, and only once.
    let asked = browser()
        .post(format!("{base}/-/auth/allow-main"))
        .bearer_auth(&session)
        .json(&serde_json::json!({"repo": REPO, "device": "laptop"}))
        .send()
        .await
        .expect("answers");
    let asked: Value = asked.json().await.expect("json");
    let request = asked["request"].as_str().expect("a request");
    assert_eq!(answer_allow_main(base, bob, request, true).await, 404);
    assert_eq!(answer_allow_main(base, &session, request, true).await, 401);
    assert_eq!(answer_allow_main(base, alice, request, false).await, 204);
    assert_eq!(answer_allow_main(base, alice, request, true).await, 404);

    // Signing out ends the tokens too, and takes tt out of Git's configuration.
    let output = laptop.run(&["logout", "--forge", base], None);
    assert!(output.status.success(), "{}", text(&output));
    assert_eq!(
        advertises(&url, "git-upload-pack", read).await.status(),
        401
    );
    let (still_set, _) = git(&laptop, &["config", "--global", "--get-all", &helper]);
    assert!(!still_set, "the helper is still configured");

    // Without a sign-in, and nobody at a terminal, Git says what to do instead of asking.
    works(
        &laptop,
        &[
            "config",
            "--global",
            &helper,
            &format!("!'{}' git credential", tt.display()),
        ],
    );
    works(
        &laptop,
        &[
            "config",
            "--global",
            &format!("credential.{base}.useHttpPath"),
            "true",
        ],
    );
    is_refused(&laptop, &["push", "origin", "main:x"], "tt login");

    // A configuration that something else manages, as home-manager does, doesn't stop signing out.
    let home = laptop.home.path();
    let config = [home.join(".gitconfig"), home.join("config/git/config")]
        .into_iter()
        .find(|path| path.exists())
        .expect("Git's global configuration");
    std::fs::write(config.with_added_extension("lock"), "").expect("lock it");
    let output = laptop.run(&["logout", "--forge", base], None);
    assert!(output.status.success(), "{}", text(&output));
    assert!(
        text(&output).contains("could not be changed"),
        "{}",
        text(&output)
    );
}
