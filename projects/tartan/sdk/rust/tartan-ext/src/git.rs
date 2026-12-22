//! The `git` import: where the repository's refs point, and moving a branch. The manifest
//! declares what it uses in `permissions.git`: `read`, `update`, `tag`.

use crate::Error;
use crate::bindings::tartan::ext::git as raw;

pub use raw::{Commit, CommitList, CommitQuery, Strategy, TagRequest, UpdateRequest};

/// The commit a full ref (`refs/heads/main`, `refs/tags/v1`) points to now, or `None`.
pub fn resolve(ref_name: &str) -> Result<Option<String>, Error> {
	raw::resolve(ref_name)
}

/// Whether `ancestor` is `commit` or in its history; both are full commit ids.
pub fn is_ancestor(ancestor: &str, commit: &str) -> Result<bool, Error> {
	raw::is_ancestor(ancestor, commit)
}

/// Asks the host to move `request.target` once this call has succeeded, as the person the call
/// acts for, who must have the `write` right. What came of it arrives as a `git.updated`
/// event, without subscribing: `{job, target, source, ok, …}`.
pub fn update(request: &UpdateRequest) -> Result<(), Error> {
	raw::update(request)
}

/// Asks the host to create a tag once this call has succeeded, as the person the call acts for,
/// who must have the `write` right. What came of it arrives as a `git.tagged` event, without
/// subscribing: `{job, name, commit, ok, …}`.
pub fn create_tag(request: &TagRequest) -> Result<(), Error> {
	raw::create_tag(request)
}

/// The commits `query.until` has and `query.since` lacks, newest first.
pub fn commits(query: &CommitQuery) -> Result<CommitList, Error> {
	raw::commits(query)
}
