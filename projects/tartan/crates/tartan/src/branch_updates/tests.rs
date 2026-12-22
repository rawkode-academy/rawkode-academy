//! Real Git repositories stand in for the Git host: a bare one the copy reaches as a file.

use std::path::Path;

use super::*;

struct Host {
    dir: tempfile::TempDir,
}

impl Host {
    /// `main` with one file, and `topic` with two commits on it.
    fn new() -> Self {
        let host = Self {
            dir: tempfile::tempdir().expect("temporary directory"),
        };
        host.git(&["init", "--quiet", "--initial-branch=main", "work"], ".");
        host.git(&["init", "--quiet", "--bare", "host.git"], ".");
        host.commit("base.txt", "one\ntwo\nthree\n", "base");
        host.work(&["checkout", "--quiet", "-b", "topic"]);
        host.commit("a.txt", "a\n", "add a");
        host.commit("b.txt", "b\n", "add b");
        host.push("main");
        host.push("topic");
        host
    }

    fn git(&self, args: &[&str], at: &str) -> String {
        let output = std::process::Command::new("git")
            .current_dir(self.dir.path().join(at))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_AUTHOR_NAME", "Ada")
            .env("GIT_AUTHOR_EMAIL", "ada@example.com")
            .env("GIT_COMMITTER_NAME", "Grace")
            .env("GIT_COMMITTER_EMAIL", "grace@example.com")
            .env("GIT_COMMITTER_DATE", "1700000000 +0100")
            .env("GIT_AUTHOR_DATE", "1600000000 +0200")
            .args(args)
            .output()
            .expect("run git");
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().to_owned()
    }

    fn work(&self, args: &[&str]) -> String {
        self.git(args, "work")
    }

    fn commit(&self, file: &str, text: &str, message: &str) {
        std::fs::write(self.dir.path().join("work").join(file), text).expect("write");
        self.work(&["add", "."]);
        self.work(&["commit", "--quiet", "-m", message]);
    }

    fn push(&self, branch: &str) {
        self.work(&["push", "--quiet", "--force", "../host.git", branch]);
    }

    fn tip(&self, branch: &str) -> String {
        self.git(&["rev-parse", &format!("refs/heads/{branch}")], "host.git")
    }

    /// A commit on `main` alone.
    fn advance_main(&self, file: &str, text: &str) {
        self.work(&["checkout", "--quiet", "main"]);
        self.commit(file, text, "main moves on");
        self.push("main");
    }

    fn update(&self, strategy: BranchStrategy) -> BranchUpdate {
        BranchUpdate {
            job: "1".into(),
            target: "refs/heads/main".into(),
            expected_target: self.tip("main"),
            source: "refs/heads/topic".into(),
            expected_source: self.tip("topic"),
            strategy,
            message: Some("Add letters (#1)\n\nBoth of them.".into()),
            delete_source: false,
            principal: "acct_1".into(),
            at_ms: 1_800_000_000_500,
        }
    }

    async fn run(&self, update: &BranchUpdate) -> BranchOutcome {
        let copy = Copy {
            dir: self.dir.path().join("copy.git"),
            url: path(&self.dir.path().join("host.git")),
            headers: Vec::new(),
        };
        copy.run(update).await.expect("the update runs")
    }
}

fn path(path: &Path) -> String {
    path.to_str().expect("UTF-8 path").to_owned()
}

fn code(outcome: &BranchOutcome) -> Option<RefusalCode> {
    match outcome {
        BranchOutcome::Refused { code, .. } => Some(*code),
        BranchOutcome::Landed { .. } | BranchOutcome::Tagged | BranchOutcome::Pushed(_) => None,
    }
}

#[tokio::test]
async fn a_branch_ahead_of_the_target_lands_unchanged() {
    for strategy in [BranchStrategy::FastForward, BranchStrategy::Rebase] {
        let host = Host::new();
        let mut update = host.update(strategy);
        update.delete_source = true;
        let topic = host.tip("topic");
        assert_eq!(
            host.run(&update).await,
            BranchOutcome::Landed {
                from: update.expected_target.clone(),
                to: topic.clone(),
                source_deleted: true
            }
        );
        assert_eq!(host.tip("main"), topic);
        assert_eq!(host.git(&["branch", "--list", "topic"], "host.git"), "");
    }
}

#[tokio::test]
async fn a_rebase_replays_each_commit_once() {
    let host = Host::new();
    host.advance_main("c.txt", "c\n");
    let update = host.update(BranchStrategy::Rebase);
    let first = host.run(&update).await;
    assert_eq!(code(&first), None, "{first:?}");
    let log = host.git(
        &["log", "--format=%s|%an|%at|%cn|%ct", "-4", "main"],
        "host.git",
    );
    let lines: Vec<&str> = log.lines().collect();
    assert_eq!(lines[0], "add b|Ada|1600000000|Grace|1800000000");
    assert_eq!(lines[1], "add a|Ada|1600000000|Grace|1800000000");
    assert!(lines[2].starts_with("main moves on|"));
    // The answer to the first run was lost: the second finds the same commits on the target.
    assert_eq!(host.run(&update).await, first);
    // More landed on top since then.
    host.work(&["fetch", "--quiet", "../host.git", "main"]);
    host.work(&["reset", "--quiet", "--hard", "FETCH_HEAD"]);
    host.advance_main("d.txt", "d\n");
    assert_eq!(host.run(&update).await, first);
}

#[tokio::test]
async fn a_squash_is_one_commit_with_the_given_message() {
    let host = Host::new();
    host.advance_main("c.txt", "c\n");
    let update = host.update(BranchStrategy::Squash);
    assert_eq!(code(&host.run(&update).await), None);
    assert_eq!(
        host.git(&["log", "--format=%B%an", "-1", "main"], "host.git"),
        "Add letters (#1)\n\nBoth of them.\nAda"
    );
    assert_eq!(
        host.git(&["rev-parse", "main^"], "host.git"),
        update.expected_target
    );
    assert_eq!(
        host.git(&["ls-tree", "--name-only", "main"], "host.git"),
        "a.txt\nb.txt\nbase.txt\nc.txt"
    );
}

#[tokio::test]
async fn nothing_moves_when_a_branch_did() {
    let host = Host::new();
    let stale = host.update(BranchStrategy::Rebase);
    host.advance_main("c.txt", "c\n");
    let main = host.tip("main");
    assert_eq!(
        code(&host.run(&stale).await),
        Some(RefusalCode::TargetMoved)
    );
    let stale = host.update(BranchStrategy::Rebase);
    host.work(&["checkout", "--quiet", "topic"]);
    host.commit("e.txt", "e\n", "late");
    host.push("topic");
    assert_eq!(
        code(&host.run(&stale).await),
        Some(RefusalCode::SourceMoved)
    );
    assert_eq!(host.tip("main"), main);
}

#[tokio::test]
async fn refusals_say_why() {
    let host = Host::new();
    host.advance_main("a.txt", "another a\n");
    let main = host.tip("main");
    for strategy in [BranchStrategy::Rebase, BranchStrategy::Squash] {
        assert_eq!(
            host.run(&host.update(strategy)).await,
            refused(RefusalCode::Conflict, "conflicts in a.txt")
        );
    }
    assert_eq!(
        code(&host.run(&host.update(BranchStrategy::FastForward)).await),
        Some(RefusalCode::NotFastForward)
    );
    host.work(&["checkout", "--quiet", "topic"]);
    host.work(&["merge", "--quiet", "-X", "ours", "-m", "merge", "main"]);
    host.push("topic");
    host.advance_main("z.txt", "z\n");
    assert_eq!(
        code(&host.run(&host.update(BranchStrategy::Rebase)).await),
        Some(RefusalCode::MergeCommits)
    );
    assert_ne!(host.tip("main"), main);
}

#[tokio::test]
async fn changes_the_target_has_are_empty() {
    let host = Host::new();
    host.work(&["checkout", "--quiet", "main"]);
    host.work(&["cherry-pick", "topic~1", "topic"]);
    host.commit("c.txt", "c\n", "and more");
    host.push("main");
    for strategy in [BranchStrategy::Rebase, BranchStrategy::Squash] {
        assert_eq!(
            code(&host.run(&host.update(strategy)).await),
            Some(RefusalCode::Empty)
        );
    }
}

#[test]
fn a_replayed_commit_keeps_its_change_id_and_loses_its_signature() {
    let raw = b"tree 1\nparent 2\nauthor A <a@x> 1 +0000\ncommitter C <c@x> 2 +0100\n\
        change-id kkkk\ngpgsig -----BEGIN\n line\n -----END\nencoding latin1\n\nsubject \xff\n";
    let made = replayed(raw, "t", "p", 5_999)
        .expect("a commit")
        .expect("no conflict");
    assert_eq!(
        made,
        b"tree t\nparent p\nauthor A <a@x> 1 +0000\ncommitter C <c@x> 5 +0000\n\
        change-id kkkk\nencoding latin1\n\nsubject \xff\n"
    );
    let conflict =
        b"tree 1\njj:trees 1 2 3\nauthor A <a@x> 1 +0000\ncommitter C <c@x> 2 +0100\n\nx";
    assert_eq!(replayed(conflict, "t", "p", 0).expect("a commit"), None);
}

#[tokio::test]
async fn a_tag_is_created_once_and_never_moved() {
    let host = Host::new();
    host.git(
        &["config", "uploadpack.allowAnySHA1InWant", "true"],
        "host.git",
    );
    let copy = Copy {
        dir: host.dir.path().join("copy.git"),
        url: path(&host.dir.path().join("host.git")),
        headers: Vec::new(),
    };
    let mut tag = TagCreation {
        job: "1".into(),
        name: "refs/tags/web/v1.0.0".into(),
        commit: host.tip("main"),
        message: Some("web 1.0.0".into()),
        principal: "acct_1".into(),
        at_ms: 1_800_000_000_500,
    };
    let created = copy.tag(&tag).await.expect("runs");
    assert_eq!(created, BranchOutcome::Tagged);
    let shown = host.git(
        &[
            "for-each-ref",
            "--format=%(objecttype)|%(*objectname)|%(taggername)|%(taggeremail)|%(contents:subject)",
            "refs/tags",
        ],
        "host.git",
    );
    assert_eq!(
        shown,
        format!(
            "tag|{}|Tartan|<acct_1@tartan.invalid>|web 1.0.0",
            tag.commit
        )
    );
    // The answer was lost, and the update runs again.
    assert_eq!(copy.tag(&tag).await.expect("runs"), BranchOutcome::Tagged);

    tag.commit = host.tip("topic");
    let moved = copy.tag(&tag).await.expect("runs");
    assert_eq!(code(&moved), Some(RefusalCode::TagExists));

    tag.name = "refs/tags/plain".into();
    tag.message = None;
    assert_eq!(copy.tag(&tag).await.expect("runs"), BranchOutcome::Tagged);
    assert_eq!(
        host.git(&["rev-parse", "refs/tags/plain"], "host.git"),
        tag.commit
    );

    tag.name = "refs/tags/gone".into();
    tag.commit = "d".repeat(40);
    let missing = copy.tag(&tag).await.expect("runs");
    assert_eq!(code(&missing), Some(RefusalCode::CommitMissing));
}
