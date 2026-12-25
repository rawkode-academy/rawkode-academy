//! A tree-only diff. Walking unchanged subtrees or loading patches would make impact
//! queries proportional to the monorepo or the size of its generated files.

use std::collections::{BTreeSet, HashSet};
use std::ops::ControlFlow;

use anyhow::{Result, bail};
use gix::bstr::BStr;
use gix::diff::tree::{Recorder, State, Visit, visit};
use gix::objs::TreeRefIter;
use tartan_extensions::Against;

use super::{
    GitCache, Instant, MAX_ANCESTOR_WALK, chain, finish_op, parse_oid, repository_lock,
    walk_contains,
};

/// The most paths a comparison lists.
const MAX_PATHS: usize = 10_000;
/// The most commits a comparison starts from. Only histories merged into each other again and
/// again have several.
const MAX_BASES: usize = 16;

/// The paths one commit changes against another.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChangedPaths {
    /// The files, sorted. A renamed one is listed under both names.
    pub paths: Vec<String>,
    /// Whether there are more.
    pub truncated: bool,
}

impl GitCache {
    /// Changed paths against the commit's first parent, including both ends of renames.
    /// Runs on a blocking thread like the other cache reads.
    pub fn changed_paths(
        &self,
        key: &str,
        url: &str,
        token: Option<&str>,
        commit: &str,
    ) -> Result<Vec<String>> {
        let path = self.path(key)?;
        let lock = repository_lock(&path);
        let (result, fetched) = {
            let _held = lock.lock().unwrap_or_else(|e| e.into_inner());
            let mut repo = self.open(&path)?;
            let id = parse_oid(commit)?;
            let fetched = self.ensure(&mut repo, url, token, &[id])?;
            (changed_paths(&repo, id), fetched)
        };
        if fetched {
            self.maybe_prune(&path);
        }
        result
    }

    /// The paths `head` changes against `base`, compared the way `against` says. Blocking: call it
    /// from a blocking task.
    pub fn compare(
        &self,
        key: &str,
        url: &str,
        token: Option<&str>,
        (base, head): (&str, &str),
        against: Against,
    ) -> Result<ChangedPaths> {
        let started = Instant::now();
        let span = tracing::info_span!(
            "git_cache.compare",
            key,
            against = ?against,
            outcome = tracing::field::Empty,
            otel.status_code = tracing::field::Empty,
        );
        let _entered = span.enter();
        let result = (|| -> Result<ChangedPaths> {
            let path = self.path(key)?;
            let lock = repository_lock(&path);
            let (changed, fetched) = {
                let _held = lock.lock().unwrap_or_else(|e| e.into_inner());
                let mut repo = self.open(&path)?;
                let (base, head) = (parse_oid(base)?, parse_oid(head)?);
                let fetched = self.ensure(&mut repo, url, token, &[base, head])?;
                let changed = match against {
                    Against::Shared => compare(&repo, base, head)?,
                    Against::Base => compare_directly(&repo, base, head)?,
                };
                (changed, fetched)
            };
            if fetched {
                self.maybe_prune(&path);
            }
            Ok(changed)
        })();
        finish_op("compare", started, &span, result)
    }
}

fn compare(
    repo: &gix::Repository,
    base: gix::ObjectId,
    head: gix::ObjectId,
) -> Result<ChangedPaths> {
    let Some(starts) = shared(repo, base, head)? else {
        return Ok(ChangedPaths {
            paths: Vec::new(),
            truncated: true,
        });
    };
    let after = repo
        .find_commit(head)
        .map_err(chain)?
        .tree()
        .map_err(chain)?;
    let mut changed = ChangedPaths::default();
    let trees = if starts.is_empty() {
        vec![repo.empty_tree()]
    } else {
        starts
            .into_iter()
            .map(|start| {
                repo.find_commit(start)
                    .map_err(chain)?
                    .tree()
                    .map_err(chain)
            })
            .collect::<Result<_>>()?
    };
    for before in trees {
        let (paths, complete) = diff(repo, &before, &after)?;
        changed.paths.extend(paths);
        changed.truncated |= !complete;
    }
    changed.paths.sort_unstable();
    changed.paths.dedup();
    if changed.paths.len() > MAX_PATHS {
        changed.paths.truncate(MAX_PATHS);
        changed.truncated = true;
    }
    Ok(changed)
}

/// The files whose content or mode differs between the two commits. A link or a submodule is listed
/// as itself.
fn compare_directly(
    repo: &gix::Repository,
    base: gix::ObjectId,
    head: gix::ObjectId,
) -> Result<ChangedPaths> {
    let tree = |id| repo.find_commit(id).map_err(chain)?.tree().map_err(chain);
    let (mut paths, complete) = diff(repo, &tree(base)?, &tree(head)?)?;
    let truncated = !complete || paths.len() > MAX_PATHS;
    paths.truncate(MAX_PATHS);
    Ok(ChangedPaths { paths, truncated })
}

/// The newest commits that `base` and `head` both have: usually one, none for unrelated
/// histories. `None` when they are too far apart to tell.
fn shared(
    repo: &gix::Repository,
    base: gix::ObjectId,
    head: gix::ObjectId,
) -> Result<Option<Vec<gix::ObjectId>>> {
    let mut own = HashSet::new();
    let mut parents = BTreeSet::new();
    let walk = repo
        .rev_walk([head])
        .with_hidden([base])
        .all()
        .map_err(chain)?;
    for info in walk {
        if own.len() >= MAX_ANCESTOR_WALK {
            return Ok(None);
        }
        let info = info.map_err(chain)?;
        own.insert(info.id);
        parents.extend(info.parent_ids);
    }
    if own.is_empty() {
        return Ok(Some(vec![head]));
    }
    parents.retain(|parent| !own.contains(parent));
    if parents.len() > MAX_BASES {
        return Ok(None);
    }
    let mut newest = Vec::new();
    for candidate in &parents {
        let mut older = false;
        for other in parents.iter().filter(|other| *other != candidate) {
            older = older || walk_contains(repo, *other, *candidate)?;
        }
        if !older {
            newest.push(*candidate);
        }
    }
    Ok(Some(newest))
}

fn changed_paths(repo: &gix::Repository, id: gix::ObjectId) -> Result<Vec<String>> {
    let commit = repo.find_commit(id).map_err(chain)?;
    let before = match commit.parent_ids().next() {
        Some(parent) => repo
            .find_commit(parent)
            .map_err(chain)?
            .tree()
            .map_err(chain)?,
        None => repo.empty_tree(),
    };
    let after = commit.tree().map_err(chain)?;
    let (files, complete) = diff(repo, &before, &after)?;
    if !complete {
        bail!("commit exceeds the changed path limit");
    }
    Ok(files)
}

/// The files that differ between two trees, sorted, and whether that is all of them.
fn diff(
    repo: &gix::Repository,
    before: &gix::Tree<'_>,
    after: &gix::Tree<'_>,
) -> Result<(Vec<String>, bool)> {
    let kind = after.id.kind();
    let mut visitor = Paths::default();
    let diff = gix::diff::tree(
        TreeRefIter::from_bytes(&before.data, kind),
        TreeRefIter::from_bytes(&after.data, kind),
        State::default(),
        repo,
        &mut visitor,
    );
    let complete = !matches!(diff, Err(gix::diff::tree::Error::Cancelled));
    if complete {
        diff.map_err(chain)?;
    }
    visitor.files.sort_unstable();
    Ok((visitor.files, complete))
}

/// Use gix's path tracking without retaining full object records. Bound the traversal even
/// for commits introducing a very large directory hierarchy. Never report partial impact.
#[derive(Default)]
struct Paths {
    tracker: Recorder,
    entries: usize,
    path_bytes: usize,
    files: Vec<String>,
}

impl Visit for Paths {
    fn pop_front_tracked_path_and_set_current(&mut self) {
        self.tracker.pop_front_tracked_path_and_set_current();
    }
    fn push_back_tracked_path_component(&mut self, component: &BStr) {
        self.tracker.push_back_tracked_path_component(component);
    }
    fn push_path_component(&mut self, component: &BStr) {
        self.tracker.push_path_component(component);
    }
    fn pop_path_component(&mut self) {
        self.tracker.pop_path_component();
    }
    fn visit(&mut self, change: visit::Change) -> visit::Action {
        self.entries += 1;
        self.path_bytes += self.tracker.path().len();
        if self.entries > 100_000 || self.path_bytes > 16 * 1024 * 1024 {
            return ControlFlow::Break(());
        }
        if !change.entry_mode().is_tree() {
            self.files.push(self.tracker.path().to_string());
        }
        ControlFlow::Continue(())
    }
}
