//! Listing the commits between two commits, optionally only those that touch a path.

use anyhow::Result;

use super::{
    GitCache, Instant, chain, change_id_header, finish_op, parse_oid, peel_to_commit, read_checked,
    repository_lock,
};

/// The most commits one listing looks at. A path that few commits touch would otherwise walk
/// the whole history.
const MAX_WALK: usize = 5_000;
/// The most bytes of one commit's message a listing carries.
const MAX_MESSAGE: usize = 8 * 1024;

/// Which commits to list: those `until` has and `since` lacks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommitRange {
    /// The commit whose history is left out; everything is listed without one.
    pub since: Option<String>,
    /// The newest commit.
    pub until: String,
    /// Only commits that changed something at or under this path.
    pub path: Option<String>,
    /// The most commits to list.
    pub limit: usize,
    /// Issues needs complete lines at the end of the message, never a truncated first page.
    pub closing_lines: bool,
}

/// One listed commit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListedCommit {
    /// The commit id.
    pub id: String,
    /// Jujutsu's change id, when it records one.
    pub change_id: Option<String>,
    /// The author's name.
    pub author: String,
    /// When it was committed.
    pub time_ms: u64,
    /// Its message, cut at a character boundary when it is very long.
    pub message: String,
}

/// Commits, newest first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CommitPage {
    /// The commits.
    pub commits: Vec<ListedCommit>,
    /// Whether the range has more, or was too long to look at in full.
    pub truncated: bool,
}

impl GitCache {
    /// The commits of `range` in the repository at `url`. A merge counts as touching the path
    /// only when it differs there from every parent. Blocking: call it from a blocking task.
    pub fn commits(
        &self,
        key: &str,
        url: &str,
        token: Option<&str>,
        range: &CommitRange,
    ) -> Result<CommitPage> {
        let started = Instant::now();
        let span = tracing::info_span!(
            "git_cache.commits",
            key,
            outcome = tracing::field::Empty,
            otel.status_code = tracing::field::Empty,
        );
        let _entered = span.enter();
        let result = (|| -> Result<CommitPage> {
            let path = self.path(key)?;
            let lock = repository_lock(&path);
            let (page, fetched) = {
                let _held = lock.lock().unwrap_or_else(|e| e.into_inner());
                let mut repo = self.open(&path)?;
                let until = parse_oid(&range.until)?;
                let since = range.since.as_deref().map(parse_oid).transpose()?;
                let wanted: Vec<_> = since.into_iter().chain([until]).collect();
                let fetched = self.ensure(&mut repo, url, token, &wanted)?;
                (list(&repo, until, since, range)?, fetched)
            };
            if fetched {
                self.maybe_prune(&path);
            }
            Ok(page)
        })();
        finish_op("commits", started, &span, result)
    }
}

fn list(
    repo: &gix::Repository,
    until: gix::ObjectId,
    since: Option<gix::ObjectId>,
    range: &CommitRange,
) -> Result<CommitPage> {
    let hidden = match since {
        Some(id) => peel_to_commit(repo, id)?,
        None => None,
    };
    let walk = repo
        .rev_walk([until])
        .with_hidden(hidden)
        .sorting(gix::revision::walk::Sorting::ByCommitTime(
            gix::traverse::commit::simple::CommitTimeOrder::NewestFirst,
        ))
        .all()
        .map_err(chain)?;
    let mut page = CommitPage::default();
    let mut budget = MAX_MESSAGE.saturating_mul(range.limit);
    for (looked_at, info) in walk.enumerate() {
        if looked_at >= MAX_WALK {
            page.truncated = true;
            break;
        }
        let info = info.map_err(chain)?;
        if let Some(path) = &range.path
            && !touches(repo, info.id, path)?
        {
            continue;
        }
        if page.commits.len() >= range.limit {
            page.truncated = true;
            break;
        }
        let commit = read(repo, info.id, range.closing_lines)?;
        if commit.message.len() > budget {
            page.truncated = true;
            break;
        }
        budget -= commit.message.len();
        page.commits.push(commit);
    }
    Ok(page)
}

/// What a commit has at `path`: a tree, a file or nothing.
fn entry(
    repo: &gix::Repository,
    commit: gix::ObjectId,
    path: &str,
) -> Result<Option<gix::ObjectId>> {
    let tree = repo
        .find_commit(commit)
        .map_err(chain)?
        .tree()
        .map_err(chain)?;
    Ok(tree
        .lookup_entry_by_path(path)
        .map_err(chain)?
        .map(|entry| entry.object_id()))
}

fn touches(repo: &gix::Repository, commit: gix::ObjectId, path: &str) -> Result<bool> {
    let here = entry(repo, commit, path)?;
    let found = repo.find_commit(commit).map_err(chain)?;
    let mut parents = found.parent_ids().peekable();
    if parents.peek().is_none() {
        return Ok(here.is_some());
    }
    for parent in parents {
        if entry(repo, parent.detach(), path)? == here {
            return Ok(false);
        }
    }
    Ok(true)
}

fn read(repo: &gix::Repository, id: gix::ObjectId, closing_lines: bool) -> Result<ListedCommit> {
    let (_, raw) = read_checked(repo, id)?;
    let commit = repo.find_commit(id).map_err(chain)?;
    let author = commit.author().map_err(chain)?;
    let seconds = commit.time().map_err(chain)?.seconds;
    let message = String::from_utf8_lossy(commit.message_raw().map_err(chain)?).into_owned();
    let message = if closing_lines {
        closing_paragraph(&message)
    } else {
        message
    };
    let mut end = message.len().min(MAX_MESSAGE);
    while !message.is_char_boundary(end) {
        end -= 1;
    }
    Ok(ListedCommit {
        id: id.to_string(),
        change_id: change_id_header(&raw),
        author: String::from_utf8_lossy(author.name).into_owned(),
        time_ms: u64::try_from(seconds)
            .unwrap_or_default()
            .saturating_mul(1000),
        message: if closing_lines {
            message
        } else {
            message[..end].to_owned()
        },
    })
}

/// Keep only potential closing lines in the final paragraph. Inspect the original message
/// before shortening it. A cut-off line could otherwise become an unintended instruction.
/// Enforce the same bound across the range as for other Git readers.
fn closing_paragraph(message: &str) -> String {
    let mut lines: Vec<_> = message
        .lines()
        .rev()
        .skip_while(|line| line.trim().is_empty())
        .take_while(|line| !line.trim().is_empty())
        .filter(|line| {
            line.get(..8)
                .is_some_and(|s| s.eq_ignore_ascii_case("Closes: "))
        })
        .collect();
    lines.reverse();
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::closing_paragraph;

    #[test]
    fn never_treat_a_truncated_message_as_a_closing_line() {
        let long = "x".repeat(16_384);
        let early = format!("Closes: WEB-1\n\n{long}");
        assert_eq!(closing_paragraph(&early), "");
        let late = format!("{long}\n\nCloses: WEB-1\r\ncloses: #2\n \n");
        assert_eq!(closing_paragraph(&late), "Closes: WEB-1\ncloses: #2");
        assert_eq!(closing_paragraph("  Closes: WEB-1"), "");
    }
}
