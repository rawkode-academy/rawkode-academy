//! [`GitCache`] against repositories made with the `git` command and fetched over `file://`, and
//! [`MemoryObjects`] against the same histories.

use std::path::Path;
use std::process::Command;

use tartan_extensions::Against;

use super::*;

fn git(dir: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_AUTHOR_NAME", "Tests")
        .env("GIT_AUTHOR_EMAIL", "tests@example.com")
        .env("GIT_COMMITTER_NAME", "Tests")
        .env("GIT_COMMITTER_EMAIL", "tests@example.com")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        // `HOME` alone does not hide `$XDG_CONFIG_HOME/git/config`, whose signing settings
        // (such as a `tag.gpgSign` program that reaches the network) would apply here.
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("HOME", dir)
        .output()
        .expect("git runs");
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout)
        .expect("utf-8")
        .trim()
        .to_owned()
}

/// A source repository whose commits are made with increasing dates, so newest-first order is
/// defined.
struct Source {
    _dir: tempfile::TempDir,
    path: PathBuf,
    clock: std::cell::Cell<i64>,
}

impl Source {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("source");
        std::fs::create_dir_all(&path).expect("mkdir");
        git(&path, &["init", "-q", "-b", "main"]);
        git(&path, &["config", "uploadpack.allowAnySHA1InWant", "true"]);
        Self {
            _dir: dir,
            path,
            clock: std::cell::Cell::new(1_700_000_000),
        }
    }

    fn url(&self) -> String {
        format!("file://{}", self.path.display())
    }

    /// A commit with `parents` (none for a root) and an empty tree.
    fn commit(&self, message: &str, parents: &[&str]) -> String {
        let tree = git(
            &self.path,
            &["hash-object", "-t", "tree", "-w", "/dev/null"],
        );
        let mut args = vec!["commit-tree", tree.as_str(), "-m", message];
        for parent in parents {
            args.extend(["-p", parent]);
        }
        let time = self.clock.get() + 1;
        self.clock.set(time);
        let date = format!("{time} +0000");
        let output = Command::new("git")
            .args(&args)
            .current_dir(&self.path)
            .env("GIT_AUTHOR_NAME", "Tests")
            .env("GIT_AUTHOR_EMAIL", "tests@example.com")
            .env("GIT_COMMITTER_NAME", "Tests")
            .env("GIT_COMMITTER_EMAIL", "tests@example.com")
            .env("GIT_AUTHOR_DATE", &date)
            .env("GIT_COMMITTER_DATE", &date)
            .output()
            .expect("git runs");
        assert!(output.status.success());
        let oid = String::from_utf8(output.stdout)
            .expect("utf-8")
            .trim()
            .to_owned();
        // Keep every commit reachable from a ref, as a host serves it.
        git(
            &self.path,
            &["update-ref", &format!("refs/keep/{oid}"), &oid],
        );
        oid
    }

    /// A chain of `n` commits on top of `parent`, oldest first.
    fn chain(&self, n: usize, parent: Option<&str>) -> Vec<String> {
        let mut out: Vec<String> = Vec::with_capacity(n);
        for i in 0..n {
            let parents: Vec<&str> = match out.last() {
                Some(last) => vec![last.as_str()],
                None => parent.into_iter().collect(),
            };
            out.push(self.commit(&format!("c{i}"), &parents));
        }
        out
    }

    fn tag(&self, name: &str, target: &str) -> String {
        git(&self.path, &["tag", "-a", name, "-m", name, target]);
        git(&self.path, &["rev-parse", &format!("refs/tags/{name}")])
    }

    /// Copies every object into `memory`.
    fn copy_to(&self, memory: &MemoryObjects) {
        let listing = git(
            &self.path,
            &[
                "cat-file",
                "--batch-all-objects",
                "--batch-check=%(objectname) %(objecttype)",
            ],
        );
        for line in listing.lines() {
            let (oid, kind) = line.split_once(' ').expect("oid kind");
            let output = Command::new("git")
                .args(["cat-file", kind, oid])
                .current_dir(&self.path)
                .output()
                .expect("git runs");
            assert_eq!(memory.insert(kind, output.stdout), oid);
        }
    }
}

fn cache() -> (tempfile::TempDir, GitCache) {
    let dir = tempfile::tempdir().expect("temp dir");
    let cache = GitCache::new(dir.path().join("git"), GIT_CACHE_MAX_BYTES);
    (dir, cache)
}

fn never(_: &str) -> bool {
    false
}

fn oids(walk: &Walk) -> Vec<&str> {
    walk.listed.iter().map(|(oid, _)| oid.as_str()).collect()
}

fn read(source: &Source, cache: &GitCache, new: &str, hidden: &[&str]) -> Walk {
    let hidden: Vec<String> = hidden.iter().map(|h| (*h).to_owned()).collect();
    let mut walk = cache
        .list_new_objects("acme/api", &source.url(), None, new, &hidden, WALK_LIMIT)
        .expect("a walk");
    let wanted: Vec<String> = walk.listed.iter().map(|(oid, _)| oid.clone()).collect();
    walk.raw = cache
        .read_objects("acme/api", &wanted)
        .expect("the objects");
    let memory = MemoryObjects::default();
    source.copy_to(&memory);
    let in_memory = memory
        .read_new_objects(new, &hidden, WALK_LIMIT, &never)
        .expect("a walk in memory");
    assert_eq!(
        oids(&in_memory),
        oids(&walk),
        "the fake host lists the same"
    );
    assert_eq!(in_memory.truncated, walk.truncated);
    assert_eq!(in_memory.tip_not_commit, walk.tip_not_commit);
    walk
}

#[test]
fn fast_forward_lists_the_new_commits_newest_first() {
    let source = Source::new();
    let chain = source.chain(3, None);
    let (_dir, cache) = cache();
    let walk = read(&source, &cache, &chain[2], &[&chain[0]]);
    assert_eq!(oids(&walk), vec![chain[2].as_str(), chain[1].as_str()]);
    assert!(!walk.truncated);
    assert_eq!(walk.raw.len(), 2);
    for raw in &walk.raw {
        assert_eq!(raw.kind, ObjectKind::Commit);
        assert!(raw.bytes.starts_with(b"tree "));
    }
}

#[test]
fn rewind_lists_only_the_tip() {
    let source = Source::new();
    let chain = source.chain(3, None);
    let (_dir, cache) = cache();
    let walk = read(&source, &cache, &chain[0], &[&chain[2]]);
    assert_eq!(oids(&walk), vec![chain[0].as_str()]);
}

#[test]
fn a_new_branch_of_checked_commits_reads_no_bytes() {
    let source = Source::new();
    let chain = source.chain(3, None);
    let memory = MemoryObjects::default();
    source.copy_to(&memory);
    let checked: HashSet<String> = chain.iter().cloned().collect();
    let skip = move |oid: &str| checked.contains(oid);
    let walk = memory
        .read_new_objects(&chain[2], &[], WALK_LIMIT, &skip)
        .expect("a walk");
    assert_eq!(walk.listed.len(), 3);
    assert!(walk.raw.is_empty());
    let (_dir, cache) = cache();
    let listed = cache
        .list_new_objects("acme/api", &source.url(), None, &chain[2], &[], WALK_LIMIT)
        .expect("a walk");
    assert_eq!(listed.listed, walk.listed);
    assert!(listed.raw.is_empty(), "listing reads no bytes");
}

#[test]
fn a_new_branch_hides_the_commits_of_the_others() {
    let source = Source::new();
    let main = source.chain(4, None);
    let topic = source.chain(2, Some(&main[1]));
    let elsewhere = source.chain(1, Some(&main[1]));
    let (_dir, cache) = cache();
    let walk = read(&source, &cache, &topic[1], &[&main[3]]);
    assert_eq!(oids(&walk), vec![topic[1].as_str(), topic[0].as_str()]);
    let asked = [main[3].clone(), elsewhere[0].clone(), topic[0].clone()];
    assert_eq!(
        cache.held("acme/api", &asked).expect("an answer"),
        vec![main[3].clone(), topic[0].clone()],
        "what was never fetched is left out"
    );
}

#[test]
fn a_new_ref_with_more_than_the_limit_is_truncated() {
    let source = Source::new();
    let chain = source.chain(WALK_LIMIT + 5, None);
    let (_dir, cache) = cache();
    let walk = read(&source, &cache, chain.last().expect("a tip"), &[]);
    assert_eq!(walk.listed.len(), WALK_LIMIT);
    assert!(walk.truncated);
    assert_eq!(walk.listed[0].0, *chain.last().expect("a tip"));
}

#[test]
fn force_push_lists_the_new_line() {
    let source = Source::new();
    let base = source.chain(2, None);
    let old_line = source.chain(2, Some(&base[1]));
    let new_line = source.chain(2, Some(&base[1]));
    let (_dir, cache) = cache();
    let walk = read(&source, &cache, &new_line[1], &[&old_line[1]]);
    assert_eq!(
        oids(&walk),
        vec![new_line[1].as_str(), new_line[0].as_str()]
    );
}

#[test]
fn tags_are_peeled_and_listed() {
    let source = Source::new();
    let chain = source.chain(2, None);
    let inner = source.tag("v1", &chain[1]);
    let outer = source.tag("v1-signed", &inner);
    let (_dir, cache) = cache();
    let walk = read(&source, &cache, &outer, &[&chain[0]]);
    assert_eq!(
        walk.listed,
        vec![
            (outer.clone(), ObjectKind::Tag),
            (inner.clone(), ObjectKind::Tag),
            (chain[1].clone(), ObjectKind::Commit),
        ]
    );
    assert!(walk.tip_not_commit.is_none());
    assert_eq!(walk.raw[0].kind, ObjectKind::Tag);
}

#[test]
fn a_moved_annotated_tag_lists_only_the_new_commits() {
    let source = Source::new();
    let chain = source.chain(4, None);
    let old = source.tag("v1", &chain[1]);
    git(
        &source.path,
        &["tag", "-f", "-a", "v1", "-m", "moved", &chain[3]],
    );
    let new = git(&source.path, &["rev-parse", "refs/tags/v1"]);
    assert_ne!(old, new);
    let (_dir, cache) = cache();
    let walk = read(&source, &cache, &new, &[&old]);
    assert_eq!(
        oids(&walk),
        vec![new.as_str(), chain[3].as_str(), chain[2].as_str()]
    );
}

#[test]
fn a_tag_of_a_tree_has_no_commit_tip() {
    let source = Source::new();
    let tree = git(
        &source.path,
        &["hash-object", "-t", "tree", "-w", "/dev/null"],
    );
    git(&source.path, &["update-ref", "refs/keep/tree", &tree]);
    let tag = source.tag("tree", &tree);
    let (_dir, cache) = cache();
    let walk = read(&source, &cache, &tag, &[]);
    assert_eq!(walk.listed, vec![(tag.clone(), ObjectKind::Tag)]);
    assert_eq!(walk.tip_not_commit.as_deref(), Some(tree.as_str()));
}

#[test]
fn an_object_no_longer_served_is_not_transient() {
    let source = Source::new();
    source.chain(1, None);
    let (_dir, cache) = cache();
    let gone = "1111111111111111111111111111111111111111";
    // Over `file://` the remote's reason is lost, so the fetch fails without saying why; the
    // walgit host asks walgit whether it still serves the object (`WalgitClient`).
    cache
        .list_new_objects("acme/api", &source.url(), None, gone, &[], WALK_LIMIT)
        .expect_err("not served");
    let memory = MemoryObjects::default();
    let error = memory
        .read_new_objects(gone, &[], WALK_LIMIT, &never)
        .expect_err("not served");
    assert!(error.downcast_ref::<ObjectNotServed>().is_some());
}

#[test]
fn is_ancestor_follows_history() {
    let source = Source::new();
    let chain = source.chain(3, None);
    let unrelated = source.chain(2, None);
    let (_dir, cache) = cache();
    let memory = MemoryObjects::default();
    source.copy_to(&memory);
    let check = |ancestor: &str, head: &str| {
        let fetched = cache
            .is_ancestor("acme/api", &source.url(), None, ancestor, head)
            .expect("an answer");
        assert_eq!(
            memory.is_ancestor(ancestor, head).expect("an answer"),
            fetched
        );
        fetched
    };
    assert!(check(&chain[0], &chain[2]), "an ancestor");
    assert!(check(&chain[2], &chain[2]), "the commit itself");
    assert!(!check(&chain[2], &chain[0]), "a descendant");
    assert!(!check(&unrelated[1], &chain[2]), "an unrelated history");
}

#[test]
fn the_cache_config_holds_no_token() {
    let source = Source::new();
    let chain = source.chain(2, None);
    let (dir, cache) = cache();
    cache
        .list_new_objects(
            "acme/api",
            &source.url(),
            Some("secret-git-host-token"),
            &chain[1],
            &[],
            WALK_LIMIT,
        )
        .expect("a walk");
    let config = std::fs::read_to_string(dir.path().join("git/acme/api.git/config"))
        .expect("the cache repository's config");
    assert!(!config.contains("secret-git-host-token"), "{config}");
    assert!(!config.contains("extraHeader"), "{config}");
}

#[test]
fn prunes_least_recently_used_repositories() {
    let source = Source::new();
    let chain = source.chain(1, None);
    let dir = tempfile::tempdir().expect("temp dir");
    let cache = GitCache::new(dir.path().join("git"), 1);
    for key in ["acme/one", "acme/two"] {
        cache
            .list_new_objects(key, &source.url(), None, &chain[0], &[], WALK_LIMIT)
            .expect("a walk");
    }
    assert!(!dir.path().join("git/acme/one.git").exists(), "pruned");
    assert!(
        dir.path().join("git/acme/two.git").exists(),
        "kept: just used"
    );
}

#[test]
fn reads_the_jujutsu_change_id_header() {
    let commit = b"tree 4b825dc642cb6eb9a060e54bf8d69288fbee4904\n\
author A <a@example.com> 1700000000 +0000\n\
committer A <a@example.com> 1700000000 +0000\n\
change-id zyxwvutsrqponmlkzyxwvutsrqponmlk\n\
\n\
change-id kkkk is only the message\n";
    assert_eq!(
        change_id_header(commit).as_deref(),
        Some("zyxwvutsrqponmlkzyxwvutsrqponmlk")
    );
    let plain = b"tree 4b825dc642cb6eb9a060e54bf8d69288fbee4904\n\nchange-id zzzz\n";
    assert_eq!(change_id_header(plain), None, "the message is not a header");
    let odd = b"tree 4b825dc642cb6eb9a060e54bf8d69288fbee4904\nchange-id 0123abcd\n\n";
    assert_eq!(change_id_header(odd), None, "not Jujutsu's alphabet");
}

#[test]
fn searches_a_commits_paths_and_text_files() {
    let source = Source::new();
    let files = source.path.join("work");
    std::fs::create_dir_all(files.join("src")).expect("mkdir");
    std::fs::write(files.join("README.md"), "# Api\nRun the Service.\n").expect("write");
    std::fs::write(
        files.join("src/main.rs"),
        "fn main() {\n    service::start();\n}\n",
    )
    .expect("write");
    std::fs::write(files.join("logo.bin"), b"service\0binary").expect("write");
    git(&files, &["init", "-q", "-b", "main"]);
    git(&files, &["add", "."]);
    git(&files, &["commit", "-q", "-m", "files"]);
    let commit = git(&files, &["rev-parse", "HEAD"]);
    git(
        &files,
        &["push", "-q", &source.url(), "main:refs/keep/files"],
    );
    let (_dir, cache) = cache();
    let limits = SearchLimits::default();

    let all = cache
        .search("acme/api", &source.url(), None, &commit, "", &limits)
        .expect("search");
    assert_eq!(all.paths, ["README.md", "logo.bin", "src/main.rs"]);
    assert_eq!(all.files, 3);
    assert!(all.matches.is_empty());

    // Lower case folds; the binary file is skipped.
    let found = cache
        .search("acme/api", &source.url(), None, &commit, "service", &limits)
        .expect("search");
    let lines: Vec<(&str, usize)> = found
        .matches
        .iter()
        .map(|m| (m.path.as_str(), m.line))
        .collect();
    assert_eq!(lines, [("README.md", 2), ("src/main.rs", 2)]);
    assert!(!found.truncated);

    // A capital letter matches exactly; paths match too.
    let exact = cache
        .search("acme/api", &source.url(), None, &commit, "Service", &limits)
        .expect("search");
    assert_eq!(exact.matches.len(), 1);
    let named = cache
        .search("acme/api", &source.url(), None, &commit, "main", &limits)
        .expect("search");
    assert_eq!(named.paths, ["src/main.rs"]);

    let capped = cache
        .search(
            "acme/api",
            &source.url(),
            None,
            &commit,
            "service",
            &SearchLimits {
                matches: 1,
                ..SearchLimits::default()
            },
        )
        .expect("search");
    assert_eq!(capped.matches.len(), 1);
    assert!(capped.truncated);
}

#[test]
fn a_conflicts_paths_are_those_its_terms_leave_unresolved() {
    fn at(path: &str) -> Option<&str> {
        Some(path)
    }
    // side, base, side
    assert!(unresolved_terms(&[at("one"), at("base"), at("two")]));
    assert!(
        !unresolved_terms(&[at("one"), at("base"), at("base")]),
        "only one side changed"
    );
    assert!(
        !unresolved_terms(&[at("same"), at("base"), at("same")]),
        "both made the same change"
    );
    assert!(
        !unresolved_terms(&[at("new"), None, None]),
        "added on one side only"
    );
    assert!(
        unresolved_terms(&[at("one"), None, at("two")]),
        "added differently on both"
    );
    // Four-way: every base cancels but two different sides remain.
    assert!(unresolved_terms(&[
        at("a"),
        at("b"),
        at("b"),
        at("c"),
        at("d")
    ]));
    assert!(!unresolved_terms(&[
        at("a"),
        at("b"),
        at("b"),
        at("c"),
        at("c")
    ]));
}

fn unresolved_terms(terms: &[Option<&str>]) -> bool {
    jj::unresolved(terms)
}

#[test]
fn reads_the_conflict_jujutsu_recorded_in_a_commit() {
    let source = Source::new();
    let work = source.path.join("conflict");
    std::fs::create_dir_all(&work).expect("mkdir");
    git(&work, &["init", "-q", "-b", "main"]);
    let tree = |files: &[(&str, &str)]| {
        for entry in std::fs::read_dir(&work).expect("list") {
            let entry = entry.expect("entry");
            if entry.file_name() != ".git" {
                std::fs::remove_file(entry.path()).expect("remove");
            }
        }
        for (name, text) in files {
            std::fs::write(work.join(name), text).expect("write");
        }
        git(&work, &["add", "-A"]);
        git(&work, &["write-tree"])
    };
    let base = tree(&[("a.txt", "base\n"), ("same.txt", "same\n")]);
    let one = tree(&[
        ("a.txt", "one\n"),
        ("same.txt", "same\n"),
        ("new.txt", "new\n"),
    ]);
    let two = tree(&[("a.txt", "two\n"), ("same.txt", "same\n")]);
    let listing = format!(
        "040000 tree {one}\t.jjconflict-side-0\n040000 tree {base}\t.jjconflict-base-0\n040000 tree {two}\t.jjconflict-side-1\n"
    );
    std::fs::write(source.path.join("listing"), listing).expect("write");
    // `git mktree` reads its listing from stdin.
    let visible = Command::new("git")
        .current_dir(&work)
        .args(["mktree"])
        .stdin(std::fs::File::open(source.path.join("listing")).expect("open"))
        .output()
        .expect("mktree");
    let visible = String::from_utf8(visible.stdout)
        .expect("utf-8")
        .trim()
        .to_owned();
    let raw = format!(
        "tree {visible}\nauthor A <a@example.com> 1700000000 +0000\ncommitter A <a@example.com> 1700000000 +0000\njj:trees {one} {base} {two}\nchange-id zyxwvutsrqponmlkzyxwvutsrqponmlk\n\nconflicted\n"
    );
    std::fs::write(source.path.join("commit"), raw).expect("write");
    let commit = git(
        &work,
        &[
            "hash-object",
            "-t",
            "commit",
            "-w",
            "--literally",
            source.path.join("commit").to_str().expect("utf-8"),
        ],
    );
    git(&work, &["update-ref", "refs/heads/main", &commit]);
    git(
        &work,
        &["push", "-q", &source.url(), "main:refs/keep/conflict"],
    );
    let (_dir, cache) = cache();

    let info = cache
        .jj_commits(
            "acme/api",
            &source.url(),
            None,
            std::slice::from_ref(&commit),
        )
        .expect("read");
    assert_eq!(
        info.get(&commit),
        Some(&JjCommit {
            change_id: Some("zyxwvutsrqponmlkzyxwvutsrqponmlk".to_owned()),
            conflict_sides: 2,
        })
    );

    let conflicts = cache
        .conflicts("acme/api", &source.url(), None, &commit)
        .expect("conflicts");
    assert_eq!(conflicts.sides, 2);
    let paths: Vec<&str> = conflicts.paths.iter().map(|p| p.path.as_str()).collect();
    assert_eq!(
        paths,
        ["a.txt"],
        "same.txt agrees and new.txt is one side's"
    );
    let a = &conflicts.paths[0];
    let text = |term: &Option<ConflictTerm>| term.as_ref().and_then(|t| t.text.clone());
    assert_eq!(text(&a.sides[0]).as_deref(), Some("one\n"));
    assert_eq!(text(&a.sides[1]).as_deref(), Some("two\n"));
    assert_eq!(text(&a.bases[0]).as_deref(), Some("base\n"));
    assert_eq!(a.sides[0].as_ref().map(|t| t.mode.as_str()), Some("100644"));
}

#[test]
fn impact_tracks_both_sides_of_a_move_and_skips_unchanged_files() {
    let source = Source::new();
    let path = &source.path;
    std::fs::create_dir_all(path.join("site/src")).expect("mkdir");
    std::fs::write(path.join("site/src/file"), b"some text").expect("write");
    std::fs::write(path.join("README"), b"intro").expect("write");
    git(path, &["add", "."]);
    git(path, &["commit", "-qm", "root"]);
    let root = git(path, &["rev-parse", "HEAD"]);
    std::fs::create_dir_all(path.join("mobile")).expect("mkdir");
    git(path, &["mv", "site/src/file", "mobile/file"]);
    git(path, &["commit", "-qm", "move"]);
    let moved = git(path, &["rev-parse", "HEAD"]);
    git(path, &["commit", "-qm", "empty", "--allow-empty"]);
    let empty = git(path, &["rev-parse", "HEAD"]);
    let (_dir, cache) = cache();
    let changed = |sha: &str| {
        cache
            .changed_paths("acme/mono", &source.url(), None, sha)
            .expect("impact")
    };
    assert_eq!(changed(&root), ["README", "site/src/file"]);
    assert_eq!(changed(&moved), ["mobile/file", "site/src/file"]);
    assert!(changed(&empty).is_empty());
}

#[test]
fn comparisons_start_from_what_both_commits_share() {
    let source = Source::new();
    let work = source.path.join("work");
    std::fs::create_dir_all(&work).expect("mkdir");
    let run = |args: &[&str]| {
        git(
            &source.path,
            &[
                &[
                    "--work-tree",
                    "work",
                    "-c",
                    "user.name=T",
                    "-c",
                    "user.email=t@example.com",
                ],
                args,
            ]
            .concat(),
        )
    };
    let commit = |name: &str| {
        std::fs::write(work.join(name), format!("the text of {name}\n")).expect("write");
        run(&["add", "-A"]);
        run(&["commit", "-qm", name]);
        run(&["rev-parse", "HEAD"])
    };
    let root = commit("root");
    run(&["checkout", "-qb", "topic"]);
    let topic = commit("proposal");
    run(&["checkout", "-q", "main"]);
    let main = commit("others");
    run(&["checkout", "-q", "topic"]);
    run(&["merge", "-q", "--no-edit", "main"]);
    let merged = run(&["rev-parse", "HEAD"]);
    run(&["mv", "root", "renamed"]);
    run(&["commit", "-qm", "rename"]);
    let renamed = run(&["rev-parse", "HEAD"]);
    run(&["checkout", "-q", "--orphan", "other"]);
    run(&["commit", "-qm", "unrelated"]);
    let unrelated = run(&["rev-parse", "HEAD"]);

    let (_dir, cache) = cache();
    let changed = |base: &str, head: &str| {
        let found = cache
            .compare(
                "acme/mono",
                &source.url(),
                None,
                (base, head),
                Against::Shared,
            )
            .expect("a comparison");
        assert!(!found.truncated);
        found.paths
    };
    assert_eq!(changed(&root, &topic), ["proposal"]);
    assert_eq!(changed(&main, &topic), ["proposal"], "behind");
    assert_eq!(changed(&main, &merged), ["proposal"], "main merged in");
    assert_eq!(changed(&main, &renamed), ["proposal", "renamed", "root"]);
    assert!(changed(&topic, &root).is_empty(), "nothing of its own");
    assert_eq!(
        changed(&main, &unrelated),
        ["others", "proposal", "renamed"],
        "all of an unrelated history"
    );
    let differing = |base: &str, head: &str| {
        let found = cache
            .compare(
                "acme/mono",
                &source.url(),
                None,
                (base, head),
                Against::Base,
            )
            .expect("a comparison");
        assert!(!found.truncated);
        found.paths
    };
    assert_eq!(differing(&main, &topic), ["others", "proposal"], "behind");
    assert_eq!(differing(&topic, &root), ["proposal"], "taken back");
    assert_eq!(differing(&merged, &renamed), ["renamed", "root"]);
    assert_eq!(
        differing(&main, &unrelated),
        ["proposal", "renamed", "root"]
    );
    // Over `file://` the remote's reason can be lost, as in
    // `an_object_no_longer_served_is_not_transient`, so only the failure is certain.
    cache
        .compare(
            "acme/mono",
            &source.url(),
            None,
            (&main, &"1".repeat(40)),
            Against::Shared,
        )
        .expect_err("not there");
}

#[cfg(unix)]
#[test]
fn a_direct_comparison_lists_modes_links_and_submodules_as_themselves() {
    use std::os::unix::fs::{PermissionsExt as _, symlink};

    let source = Source::new();
    let work = source.path.join("work");
    std::fs::create_dir_all(work.join("dir")).expect("mkdir");
    let run = |args: &[&str]| {
        git(
            &source.path,
            &[
                &[
                    "--work-tree",
                    "work",
                    "-c",
                    "user.name=T",
                    "-c",
                    "user.email=t@example.com",
                ],
                args,
            ]
            .concat(),
        )
    };
    std::fs::write(work.join("dir/target"), "one").expect("write");
    std::fs::write(work.join("script"), "one").expect("write");
    symlink("dir", work.join("link")).expect("link");
    let submodule = |id: &str| format!("160000,{},sub", id.repeat(40));
    run(&["add", "-A"]);
    run(&["update-index", "--add", "--cacheinfo", &submodule("1")]);
    run(&["commit", "-qm", "before"]);
    let before = run(&["rev-parse", "HEAD"]);
    let mut mode = std::fs::metadata(work.join("script"))
        .expect("mode")
        .permissions();
    mode.set_mode(0o755);
    std::fs::set_permissions(work.join("script"), mode).expect("mode");
    std::fs::remove_file(work.join("link")).expect("unlink");
    symlink("elsewhere", work.join("link")).expect("link");
    run(&["add", "script", "link"]);
    run(&["update-index", "--cacheinfo", &submodule("2")]);
    run(&["commit", "-qm", "after"]);
    let after = run(&["rev-parse", "HEAD"]);

    let (_dir, cache) = cache();
    let found = cache
        .compare(
            "acme/mono",
            &source.url(),
            None,
            (&before, &after),
            Against::Base,
        )
        .expect("a comparison");
    assert_eq!(found.paths, ["link", "script", "sub"]);
    assert!(!found.truncated);
}

#[test]
fn a_direct_comparison_stops_at_ten_thousand_files() {
    let source = Source::new();
    let work = source.path.join("work");
    std::fs::create_dir_all(&work).expect("mkdir");
    let commit = |name: &str| {
        for args in [
            &["--work-tree", "work", "add", "-A"][..],
            &[
                "-c",
                "user.name=T",
                "-c",
                "user.email=t@example.com",
                "commit",
                "-qm",
                name,
            ],
        ] {
            git(&source.path, args);
        }
        git(&source.path, &["rev-parse", "HEAD"])
    };
    std::fs::write(work.join("README"), "one").expect("write");
    let before = commit("before");
    for n in 0..10_001 {
        std::fs::write(work.join(format!("{n:05}")), "").expect("write");
    }
    let after = commit("after");
    let (_dir, cache) = cache();
    let found = cache
        .compare(
            "acme/mono",
            &source.url(),
            None,
            (&before, &after),
            Against::Base,
        )
        .expect("a comparison");
    assert_eq!(found.paths.len(), 10_000);
    assert!(found.truncated);
}

#[test]
fn dotted_repo_names_do_not_collide_and_evicted_reads_refetch() {
    let source = Source::new();
    let chain = source.chain(1, None);
    let (dir, cache) = cache();

    let p1 = cache.path("acme/app.v1").expect("path 1");
    let p2 = cache.path("acme/app.v2").expect("path 2");
    assert_ne!(p1, p2);
    assert!(p1.ends_with("app.v1.git"), "{}", p1.display());
    assert!(p2.ends_with("app.v2.git"), "{}", p2.display());

    // Fetch, then remove (simulating eviction between list_new_objects and read_objects).
    let walk = cache
        .list_new_objects(
            "acme/app.v1",
            &source.url(),
            None,
            &chain[0],
            &[],
            WALK_LIMIT,
        )
        .expect("list");
    assert_eq!(walk.listed.len(), 1);
    cache.remove_repo("acme/app.v1");
    assert!(!dir.path().join("git/acme/app.v1.git").exists());

    // `read_objects_or_fetch` recovers seamlessly from eviction.
    let raw = cache
        .read_objects_or_fetch("acme/app.v1", &source.url(), None, &[chain[0].clone()])
        .expect("read after eviction");
    assert_eq!(raw.len(), 1);
    assert_eq!(raw[0].oid, chain[0]);
}

#[test]
fn files_keep_their_full_paths_in_nested_directories() {
    let source = Source::new();
    let work = source.path.join("work");
    for (path, contents) in [
        ("env.cue", "root"),
        ("projects/a/api/env.cue", "api"),
        ("projects/a/codegen/gen.cue", "codegen"),
        ("projects/a/env.cue", "a"),
        ("projects/a/service.cue", "service"),
        ("projects/b/env.cue", "b"),
        ("zz/env.cue", "zz"),
    ] {
        let file = work.join(path);
        std::fs::create_dir_all(file.parent().expect("parent")).expect("mkdir");
        std::fs::write(file, contents).expect("write");
    }
    git(&work, &["init", "-q", "-b", "main"]);
    git(&work, &["add", "."]);
    git(&work, &["commit", "-q", "-m", "files"]);
    let commit = git(&work, &["rev-parse", "HEAD"]);
    git(
        &work,
        &["push", "-q", &source.url(), "main:refs/keep/files"],
    );
    let (_dir, cache) = cache();

    let found = cache
        .files(
            "acme/mono",
            &source.url(),
            None,
            &commit,
            |path| path.ends_with(".cue"),
            100,
            1 << 20,
        )
        .expect("files");
    let found: Vec<(&str, &str)> = found
        .iter()
        .map(|(path, contents)| (path.as_str(), contents.as_str()))
        .collect();
    assert_eq!(
        found,
        [
            ("env.cue", "root"),
            ("projects/a/api/env.cue", "api"),
            ("projects/a/codegen/gen.cue", "codegen"),
            ("projects/a/env.cue", "a"),
            ("projects/a/service.cue", "service"),
            ("projects/b/env.cue", "b"),
            ("zz/env.cue", "zz"),
        ]
    );

    let all = cache
        .search(
            "acme/mono",
            &source.url(),
            None,
            &commit,
            "",
            &SearchLimits::default(),
        )
        .expect("search");
    assert!(all.paths.contains(&"projects/a/codegen/gen.cue".to_owned()));
    assert!(all.paths.contains(&"projects/b/env.cue".to_owned()));
}

/// Commits `text` to `file` on the source's checked-out branch, a second after the last one.
fn commit_file(source: &Source, file: &str, text: &str, message: &str) -> String {
    let path = source.path.join(file);
    std::fs::create_dir_all(path.parent().expect("a directory")).expect("mkdir");
    std::fs::write(path, text).expect("write");
    git(&source.path, &["add", "."]);
    let tree = git(&source.path, &["write-tree"]);
    let parent = Command::new("git")
        .args(["rev-parse", "--verify", "--quiet", "HEAD"])
        .current_dir(&source.path)
        .output()
        .expect("git runs");
    let parent = String::from_utf8(parent.stdout).expect("utf-8");
    let time = source.clock.get() + 1;
    source.clock.set(time);
    let mut args = vec!["commit-tree", tree.as_str(), "-m", message];
    if !parent.trim().is_empty() {
        args.extend(["-p", parent.trim()]);
    }
    let output = Command::new("git")
        .args(&args)
        .current_dir(&source.path)
        .env("GIT_AUTHOR_NAME", "Ada")
        .env("GIT_AUTHOR_EMAIL", "ada@example.com")
        .env("GIT_COMMITTER_NAME", "Tests")
        .env("GIT_COMMITTER_EMAIL", "tests@example.com")
        .env("GIT_COMMITTER_DATE", format!("{time} +0000"))
        .output()
        .expect("git runs");
    assert!(output.status.success());
    let oid = String::from_utf8(output.stdout)
        .expect("utf-8")
        .trim()
        .to_owned();
    git(&source.path, &["update-ref", "HEAD", &oid]);
    oid
}

#[test]
fn commits_are_listed_between_two_and_under_a_path() {
    let source = Source::new();
    let first = commit_file(&source, "web/a.txt", "1", "feat: start");
    let api = commit_file(&source, "api/a.txt", "1", "feat(api): start");
    let web = commit_file(&source, "web/a.txt", "2", "fix(web): more\n\nWhy.");
    let sibling = commit_file(&source, "website/a.txt", "1", "chore: website");
    let dir = tempfile::tempdir().expect("temp dir");
    let cache = GitCache::new(dir.path(), GIT_CACHE_MAX_BYTES);
    let list = |since: Option<&str>, path: Option<&str>, limit: usize| {
        let range = CommitRange {
            since: since.map(str::to_owned),
            until: sibling.clone(),
            closing_lines: false,
            path: path.map(str::to_owned),
            limit,
        };
        let page = cache
            .commits("acme/api", &source.url(), None, &range)
            .expect("lists");
        let ids: Vec<String> = page.commits.iter().map(|c| c.id.clone()).collect();
        (ids, page)
    };
    let (ids, page) = list(None, None, 10);
    assert_eq!(ids, [&sibling, &web, &api, &first].map(Clone::clone));
    assert!(!page.truncated);
    assert_eq!(page.commits[1].author, "Ada");
    assert_eq!(page.commits[1].message, "fix(web): more\n\nWhy.\n");
    assert_eq!(page.commits[1].time_ms, 1_700_000_003_000);

    assert_eq!(
        list(Some(&first), None, 10).0,
        [&sibling, &web, &api].map(Clone::clone)
    );
    assert_eq!(
        list(None, Some("web"), 10).0,
        [&web, &first].map(Clone::clone)
    );
    assert_eq!(
        list(Some(&first), Some("web"), 10).0,
        std::slice::from_ref(&web)
    );
    assert!(list(Some(&first), Some("gone"), 10).0.is_empty());
    let (ids, page) = list(None, Some("web"), 1);
    assert_eq!((ids, page.truncated), (vec![web], true));
}
