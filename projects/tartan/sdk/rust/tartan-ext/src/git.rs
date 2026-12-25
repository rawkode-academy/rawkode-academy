//! The `git` import: where the repository's refs point, moving a branch, fetching a proposal and
//! pushing to other Git hosts. The manifest declares what it uses in `permissions.git`: `read`,
//! `update`, `tag`, `fetch`, `push`.

use crate::Error;
use crate::bindings::tartan::ext::git as raw;

pub use raw::{
	ApproveRequest, Commit, CommitList, CommitQuery, FetchRequest, Lease, PathList, PushMode, PushRequest,
	Strategy, TagRequest, UpdateRequest,
};

/// Self-reported MCP client for this exact pull opening, if recorded.
pub fn opening_client(commit: &str, number: u32) -> Result<Option<String>, Error> {
	raw::opening_client(commit, number)
}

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

/// Asks the host to copy a branch of another repository to `request.target` once this call has
/// succeeded, as the person the call acts for, who needs the `participate` right. What came of
/// it arrives as a `git.fetched` event, without subscribing: `{job, target, ok, commit, …}`.
pub fn fetch(request: &FetchRequest) -> Result<(), Error> {
	raw::fetch(request)
}

/// Asks the host to let CI run for a fetched commit once this call has succeeded, as the person
/// the call acts for, who must have the `write` right. What came of it arrives as a
/// `git.approved` event, without subscribing: `{job, source, commit, ok, …}`.
pub fn approve(request: &ApproveRequest) -> Result<(), Error> {
	raw::approve(request)
}

/// The commits `query.until` has and `query.since` lacks, newest first.
pub fn commits(query: &CommitQuery) -> Result<CommitList, Error> {
	raw::commits(query)
}

/// The files `commit` changes against the newest commit it shares with `base`, a renamed one under
/// both names. [`Error::NotFound`] when the repository lacks one of them: a gate that is asked
/// about a push passes that on, and is asked again once the push's commits have arrived.
pub fn changed_paths(base: &str, commit: &str) -> Result<PathList, Error> {
	raw::changed_paths(base, commit)
}

/// The files whose content or mode differs between the two commits themselves, whatever they have in
/// common. Otherwise like [`changed_paths`].
pub fn differing_paths(base: &str, commit: &str) -> Result<PathList, Error> {
	raw::differing_paths(base, commit)
}

/// The public half of the installation's deploy key `name`, or `None` before one is made.
pub fn deploy_key(name: &str) -> Result<Option<String>, Error> {
	raw::deploy_key(name)
}

/// Makes the deploy key `name` unless it exists, for a caller with the `admin` right, and
/// returns its public half, which the admins of a Git host add there with write access.
pub fn make_deploy_key(name: &str) -> Result<String, Error> {
	raw::make_deploy_key(name)
}

/// Asks the host to push `request.branches` and their tags to `request.url` once this call has succeeded.
/// The host reaches only remotes on hosts that the configuration names in a setting the
/// manifest's `egress.from` lists. What came of it arrives as a `git.pushed` event, without
/// subscribing: `{job, ok, held, deleted, refused, …}`.
pub fn push(request: &PushRequest) -> Result<(), Error> {
	raw::push(request)
}
