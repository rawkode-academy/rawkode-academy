//! What Jujutsu records in the Git commits it writes: a change id (`change-id`) and, for a
//! commit with unresolved conflicts, the trees of the conflict (`jj:trees`).
//!
//! A conflict is a merge of trees written `A₀ - B₀ + A₁ - B₁ + … + Aₙ`: `n + 1` sides and `n`
//! bases, stored in that order in `jj:trees` (side, base, side, …). The Git tree of such a
//! commit holds the terms under `.jjconflict-*` directories, so every term is reachable from
//! the commit. A path is conflicted when its terms do not simplify to one side: each base that
//! equals a side cancels with it, as Jujutsu simplifies a merge.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};

use super::{MAX_TREE_ENTRIES, chain, change_id_header, parse_oid, walk_tree_entries};

/// What Jujutsu recorded in one commit.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct JjCommit {
    /// Its change id, in Jujutsu's reverse-hex alphabet.
    pub change_id: Option<String>,
    /// How many sides its unresolved conflict has; 0 for a commit with none.
    pub conflict_sides: usize,
}

/// One term of a conflicted path: a file in one side or base, or nothing there.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConflictTerm {
    /// The blob.
    pub oid: String,
    /// Its Git file mode, such as `100644`.
    pub mode: String,
    /// The text of a UTF-8 blob up to 256 KiB, or `None` for any other object.
    pub text: Option<String>,
}

/// A path whose terms do not resolve.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConflictPath {
    /// The file.
    pub path: String,
    /// The sides, in order (`None` where a side has no file).
    pub sides: Vec<Option<ConflictTerm>>,
    /// The bases between them: base `i` is what sides `i` and `i + 1` both started from.
    pub bases: Vec<Option<ConflictTerm>>,
}

/// A commit's unresolved conflict, path by path.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Conflicts {
    /// The commit.
    pub sha: String,
    /// How many sides the conflict has; 0 when the commit has none.
    pub sides: usize,
    /// The conflicted paths, sorted.
    pub paths: Vec<ConflictPath>,
    /// Whether the 200-path limit cut the list short.
    pub truncated: bool,
}

/// Texts longer than this are left out of a conflict term.
pub(crate) const CONFLICT_TEXT_BYTES: u64 = 256 * 1024;
/// The most conflicted paths answered.
pub(crate) const CONFLICT_PATHS: usize = 200;

/// The `jj:trees` header of a raw commit: the conflict's terms, side first, alternating with
/// bases. `None` when the commit has none, or the header is malformed (an even count, or one
/// tree, which Jujutsu never writes).
pub(crate) fn conflict_trees(commit: &[u8]) -> Option<Vec<String>> {
    for line in commit.split(|b| *b == b'\n') {
        if line.is_empty() {
            return None;
        }
        if let Some(value) = line.strip_prefix(b"jj:trees ") {
            let value = std::str::from_utf8(value).ok()?;
            let trees: Vec<String> = value.split(' ').map(str::to_owned).collect();
            let valid = trees.len() >= 3
                && trees.len() % 2 == 1
                && trees.iter().all(|t| {
                    matches!(t.len(), 40 | 64) && t.bytes().all(|b| b.is_ascii_hexdigit())
                });
            return valid.then_some(trees);
        }
    }
    None
}

/// What Jujutsu recorded in a raw commit.
pub(crate) fn jj_commit(commit: &[u8]) -> JjCommit {
    JjCommit {
        change_id: change_id_header(commit),
        conflict_sides: conflict_trees(commit).map_or(0, |trees| trees.len().div_ceil(2)),
    }
}

/// Whether a path's terms (side, base, side, …) stay conflicted once each base that equals a
/// side cancels with it.
pub(crate) fn unresolved<T: PartialEq + Clone>(terms: &[T]) -> bool {
    let mut sides: Vec<T> = terms.iter().step_by(2).cloned().collect();
    let mut bases: Vec<T> = terms.iter().skip(1).step_by(2).cloned().collect();
    let mut i = 0;
    while i < bases.len() {
        if let Some(at) = sides.iter().position(|side| *side == bases[i]) {
            sides.remove(at);
            bases.remove(i);
        } else {
            i += 1;
        }
    }
    sides.len() > 1 && sides.iter().any(|side| *side != sides[0])
}

/// Maximum trees allowed in a `jj:trees` header before refusing to expand conflicts.
const MAX_CONFLICT_TREES: usize = 31;

type Entry = (gix::objs::tree::EntryMode, gix::ObjectId);

fn files(repo: &gix::Repository, tree: gix::ObjectId) -> Result<BTreeMap<String, Entry>> {
    let tree = repo.find_tree(tree).map_err(chain)?;
    let (entries, truncated) = walk_tree_entries(repo, &tree, MAX_TREE_ENTRIES, false)?;
    if truncated {
        bail!(
            "conflict tree {} exceeds {MAX_TREE_ENTRIES} entries",
            tree.id
        );
    }
    Ok(entries
        .into_iter()
        .map(|(path, mode, oid)| (path, (mode, oid)))
        .collect())
}

fn term(repo: &gix::Repository, entry: Option<&Entry>) -> Result<Option<ConflictTerm>> {
    let Some((mode, oid)) = entry else {
        return Ok(None);
    };
    let text =
        if mode.is_blob() && repo.find_header(*oid).map_err(chain)?.size() <= CONFLICT_TEXT_BYTES {
            let blob = repo.find_object(*oid).map_err(chain)?;
            String::from_utf8(blob.data.clone()).ok()
        } else {
            None
        };
    Ok(Some(ConflictTerm {
        oid: oid.to_string(),
        mode: format!("{:o}", mode.value()),
        text,
    }))
}

/// The conflicted paths of commit `id`, read from the trees its `jj:trees` header names.
pub(crate) fn conflicts_of(repo: &gix::Repository, id: gix::ObjectId) -> Result<Conflicts> {
    let commit = repo.find_object(id).map_err(chain)?;
    if commit.kind != gix::object::Kind::Commit {
        bail!("{id} is not a commit");
    }
    let mut out = Conflicts {
        sha: id.to_string(),
        ..Conflicts::default()
    };
    let Some(trees) = conflict_trees(&commit.data) else {
        return Ok(out);
    };
    if trees.len() > MAX_CONFLICT_TREES {
        bail!(
            "commit {id} has {} conflict trees (max {MAX_CONFLICT_TREES})",
            trees.len()
        );
    }
    out.sides = trees.len().div_ceil(2);
    let terms: Vec<BTreeMap<String, Entry>> = trees
        .iter()
        .map(|tree| files(repo, parse_oid(tree)?))
        .collect::<Result<_>>()?;
    let paths: BTreeSet<&String> = terms.iter().flat_map(BTreeMap::keys).collect();
    for path in paths {
        let entries: Vec<Option<&Entry>> = terms.iter().map(|t| t.get(path)).collect();
        if !unresolved(&entries) {
            continue;
        }
        if out.paths.len() == CONFLICT_PATHS {
            out.truncated = true;
            break;
        }
        let mut sides = Vec::new();
        let mut bases = Vec::new();
        for (i, entry) in entries.into_iter().enumerate() {
            let term = term(repo, entry)?;
            if i % 2 == 0 {
                sides.push(term);
            } else {
                bases.push(term);
            }
        }
        out.paths.push(ConflictPath {
            path: path.clone(),
            sides,
            bases,
        });
    }
    Ok(out)
}
