//! The `builds` import: the pipelines the forge runs, and starting one on the default branch. The
//! manifest declares what it uses in `permissions.builds`: `read`, `start`.

use crate::Error;
use crate::bindings::tartan::ext::builds as raw;

pub use raw::{Pipeline, StartRequest};

/// The pipelines the default branch declares, sorted by project and name; the project's own for
/// a project's installation.
pub fn pipelines() -> Result<Vec<Pipeline>, Error> {
	raw::pipelines()
}

/// Asks the host to start a pipeline on the default branch once this call has succeeded: from a
/// timer one that has a schedule, otherwise a `manual` one for the person the call acts for, who
/// needs the `write` right or `builds.run`. What came of it arrives as a `build.started` event,
/// without subscribing: `{job, project, pipeline, ok, runId | code, message}`.
pub fn start(request: &StartRequest) -> Result<(), Error> {
	raw::start(request)
}
