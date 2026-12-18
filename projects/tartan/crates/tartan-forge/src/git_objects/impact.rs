//! A tree-only diff. Walking unchanged subtrees or loading patches would make impact
//! queries proportional to the monorepo or the size of its generated files.

use std::ops::ControlFlow;

use anyhow::{Result, bail};
use gix::bstr::BStr;
use gix::diff::tree::{Recorder, State, Visit, visit};
use gix::objs::TreeRefIter;

use super::{GitCache, chain, parse_oid, repository_lock};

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
    let mut visitor = Paths::default();
    let diff = gix::diff::tree(
        TreeRefIter::from_bytes(&before.data, id.kind()),
        TreeRefIter::from_bytes(&after.data, id.kind()),
        State::default(),
        repo,
        &mut visitor,
    );
    if matches!(diff, Err(gix::diff::tree::Error::Cancelled)) {
        bail!("commit exceeds the changed path limit");
    }
    diff.map_err(chain)?;
    visitor.files.sort_unstable();
    Ok(visitor.files)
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
