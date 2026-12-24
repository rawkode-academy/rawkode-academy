//! The `builds` import: the pipelines the forge runs, and starting one on the default branch. The
//! manifest declares what it uses in `permissions.builds`: `read`, `start`.

use crate::Error;
use crate::bindings::tartan::ext::builds as raw;

pub use raw::{Input, Pipeline, PipelineInputs, StartRequest};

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

/// What people may set when they start a pipeline, for each one that declares something.
pub fn inputs() -> Result<Vec<PipelineInputs>, Error> {
	raw::inputs()
}

/// Like [`start`], for a person, with what they chose for the pipeline's inputs. An error names
/// the input whose value the declaration doesn't allow.
pub fn start_with(request: &StartRequest, inputs: &[(String, String)]) -> Result<(), Error> {
	raw::start_with(request, inputs)
}
