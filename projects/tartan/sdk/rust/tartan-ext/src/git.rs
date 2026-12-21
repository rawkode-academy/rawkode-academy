//! The `git` import: where the repository's refs point, and moving a branch. The manifest
//! declares what it uses in `permissions.git`: `read`, `update`.

use crate::Error;
use crate::bindings::tartan::ext::git as raw;

pub use raw::{Strategy, UpdateRequest};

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
