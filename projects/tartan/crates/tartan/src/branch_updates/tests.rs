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
            rights: Vec::new(),
            at_ms: 1_800_000_000_500,
        }
    }

    async fn run(&self, update: &BranchUpdate) -> BranchOutcome {
        self.run_with(update, None).await
    }

    async fn run_with(
        &self,
        update: &BranchUpdate,
        rule: Option<&dyn LandingRule>,
    ) -> BranchOutcome {
        let copy = Copy {
            dir: self.dir.path().join("copy.git"),
            url: path(&self.dir.path().join("host.git")),
            headers: Vec::new(),
        };
        copy.run(update, rule).await.expect("the update runs")
    }
}

fn path(path: &Path) -> String {
    path.to_str().expect("UTF-8 path").to_owned()
}

fn code(outcome: &BranchOutcome) -> Option<RefusalCode> {
    match outcome {
        BranchOutcome::Refused { code, .. } => Some(*code),
        _ => None,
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

/// Refuses what changes `guarded/list.txt`, as the rule about `access` reads files.
struct Guarded;

#[async_trait]
impl LandingRule for Guarded {
    async fn refusal(
        &self,
        before: &dyn ConfigSource,
        after: &dyn ConfigSource,
    ) -> Result<Option<String>> {
        assert_eq!(after.list("missing").await?, None);
        assert_eq!(after.read("guarded").await?, None, "a directory is no file");
        let names = after.list("").await?.expect("the root").into_iter();
        let guarded = names.filter(|entry| entry.is_dir).map(|entry| entry.name);
        assert_eq!(guarded.collect::<Vec<_>>(), ["guarded"]);
        let (old, new) = (
            before.read("guarded/list.txt").await?,
            after.read("guarded/list.txt").await?,
        );
        Ok((old != new).then(|| "guarded".to_owned()))
    }
}

#[tokio::test]
async fn a_rule_sees_what_would_land_and_may_refuse_it() {
    let host = Host::new();
    std::fs::create_dir(host.dir.path().join("work/guarded")).expect("directory");
    host.advance_main("guarded/list.txt", "ada\n");
    // The branch is behind and does not have the file; what lands on the target does.
    for strategy in [BranchStrategy::Squash, BranchStrategy::Rebase] {
        let main = host.tip("main");
        let outcome = host.run_with(&host.update(strategy), Some(&Guarded)).await;
        assert_eq!(code(&outcome), None, "{outcome:?}");
        host.git(&["update-ref", "refs/heads/main", &main], "host.git");
    }
    host.work(&["checkout", "--quiet", "topic"]);
    host.work(&["rebase", "--quiet", "main"]);
    host.commit("guarded/list.txt", "ada\neve\n", "add eve");
    host.push("topic");
    let main = host.tip("main");
    for strategy in [
        BranchStrategy::Squash,
        BranchStrategy::Rebase,
        BranchStrategy::FastForward,
    ] {
        let outcome = host.run_with(&host.update(strategy), Some(&Guarded)).await;
        assert!(code(&outcome).is_some(), "{outcome:?}");
        assert_eq!(host.tip("main"), main);
    }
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
        rights: Vec::new(),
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

/// Somebody's fork, reached as a file, and a proposal from it.
impl Host {
    fn fork(&self) {
        self.git(&["clone", "--quiet", "--bare", "host.git", "fork.git"], ".");
    }

    fn proposal(&self, branch: &str) -> RemoteFetch {
        RemoteFetch {
            job: "1".into(),
            url: format!("file://{}", path(&self.dir.path().join("fork.git"))),
            branch: format!("refs/heads/{branch}"),
            target: "refs/pulls/7/head".into(),
            onto: "refs/heads/main".into(),
            principal: "acct_1".into(),
        }
    }

    fn copy(&self) -> Copy {
        Copy {
            dir: self.dir.path().join("copy.git"),
            url: path(&self.dir.path().join("host.git")),
            headers: Vec::new(),
        }
    }

    async fn fetch(&self, fetch: &RemoteFetch) -> BranchOutcome {
        let copy = self.copy();
        let known = copy.bring(&fetch.onto).await.expect("the target is read");
        let own = tempfile::tempdir().expect("temporary directory");
        copy.fetch(fetch, known, own.path(), true)
            .await
            .expect("the fetch runs")
    }

    /// Every ref of the Git host and its commit.
    fn refs(&self) -> String {
        self.git(
            &["for-each-ref", "--format=%(refname) %(objectname)"],
            "host.git",
        )
    }
}

#[tokio::test]
async fn a_branch_of_another_repository_becomes_a_proposal_that_can_land() {
    let host = Host::new();
    host.fork();
    host.work(&["checkout", "--quiet", "topic"]);
    host.commit("fork.txt", "fork\n", "from the fork");
    host.work(&["push", "--quiet", "../fork.git", "topic"]);
    let commit = host.work(&["rev-parse", "HEAD"]);
    host.advance_main("c.txt", "c\n");
    let before = host.refs();

    let fetch = host.proposal("topic");
    let fetched = BranchOutcome::Fetched {
        commit: commit.clone(),
    };
    assert_eq!(host.fetch(&fetch).await, fetched);
    assert_eq!(host.fetch(&fetch).await, fetched, "again");
    assert_eq!(
        host.refs(),
        format!("{before}\nrefs/pulls/7/head {commit}"),
        "nothing but the proposal's ref"
    );

    // Only the commit that was looked at is approved.
    let mut approval = CiApproval {
        job: "2".into(),
        proposal: fetch.target.clone(),
        commit: host.tip("main"),
        principal: "acct_1".into(),
    };
    let copy = host.copy();
    let outcome = copy.approve(&approval).await.expect("the approval runs");
    assert_eq!(code(&outcome), Some(RefusalCode::SourceMoved));
    assert!(!host.refs().contains("checks"));
    approval.commit = commit.clone();
    let outcome = copy.approve(&approval).await.expect("the approval runs");
    assert_eq!(outcome, BranchOutcome::Approved);
    assert!(
        host.refs()
            .contains(&format!("refs/pulls/7/checks {commit}"))
    );

    // Rewritten there, it replaces the proposal, and the approval stays with the old commit.
    host.work(&["checkout", "--quiet", "topic"]);
    host.work(&["commit", "--quiet", "--amend", "-m", "reworded"]);
    host.work(&["push", "--quiet", "--force", "../fork.git", "topic"]);
    let reworded = host.work(&["rev-parse", "HEAD"]);
    assert_eq!(
        host.fetch(&fetch).await,
        BranchOutcome::Fetched {
            commit: reworded.clone()
        }
    );
    assert!(
        host.refs()
            .contains(&format!("refs/pulls/7/checks {commit}"))
    );

    let mut update = host.update(BranchStrategy::Rebase);
    update.source = fetch.target.clone();
    update.expected_source = reworded;
    let landed = host.run(&update).await;
    assert_eq!(code(&landed), None, "{landed:?}");
    assert_eq!(
        host.git(&["log", "--format=%s", "-2", "main"], "host.git"),
        "reworded\nadd b"
    );
}

#[tokio::test]
async fn a_proposal_that_cannot_be_read_says_why() {
    let host = Host::new();
    host.fork();
    let before = host.refs();
    let missing = host.fetch(&host.proposal("nothing")).await;
    assert_eq!(code(&missing), Some(RefusalCode::BranchMissing));

    host.work(&["checkout", "--quiet", "--orphan", "alone"]);
    host.commit("x.txt", "x\n", "another beginning");
    host.work(&["push", "--quiet", "../fork.git", "alone"]);
    let alone = host.fetch(&host.proposal("alone")).await;
    assert_eq!(code(&alone), Some(RefusalCode::Unrelated));

    let mut gone = host.proposal("topic");
    gone.url.push_str("-gone");
    assert_eq!(
        code(&host.fetch(&gone).await),
        Some(RefusalCode::Unreachable)
    );
    assert_eq!(host.refs(), before);
}

#[tokio::test]
async fn only_public_https_addresses_are_reached() {
    for url in [
        "http://example.com/ada/api",
        "file:///etc",
        "ssh://git@example.com/ada/api",
        "https://example.com:8443/ada/api",
        "https://ada:secret@example.com/ada/api",
        "https://127.0.0.1/ada/api",
        "https://0x7f.1/ada/api",
        "https://169.254.169.254/latest",
        "https://[::1]/ada/api",
        "https://[::ffff:10.0.0.5]/ada/api",
        "https://localhost/ada/api",
        "https://localhost./ada/api",
        "not an address",
    ] {
        let refusal = remote::Remote::find(url, false).await.expect_err(url);
        assert_eq!(code(&refusal), Some(RefusalCode::Refused), "{url}");
    }
    remote::Remote::find("https://1.1.1.1/ada/api/?tab=x#y", false)
        .await
        .expect("a public address");
}

#[tokio::test]
async fn a_git_command_can_be_held_to_a_file_size() {
    let host = Host::new();
    let limits = crate::import::git::Limits {
        file_bytes: 64 * 1024,
        memory_bytes: 3 * 1024 * 1024 * 1024,
    };
    // Bytes that do not compress.
    let mut state = 1_u64;
    let noise: Vec<u8> = (0..256 * 1024)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state as u8
        })
        .collect();
    std::fs::write(host.dir.path().join("work/noise"), noise).expect("write");
    let run = |file: &'static str| {
        let mut git = crate::import::git::limited_command(&git_bin(), limits);
        git.args(["hash-object", "-w", file])
            .current_dir(host.dir.path().join("work"));
        async move { git.output().await.expect("run git").status.success() }
    };
    assert!(run("base.txt").await);
    assert!(!run("noise").await);
}
