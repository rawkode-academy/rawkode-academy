//! Native CI runner backend interface, deterministic test double, and strict report validation.

pub mod backend;
pub mod registry;
pub mod report;

pub use backend::{
    BackendError, CreateInstanceRequest, DisabledRunnerBackend, ExitDiagnostics, InstanceHandle,
    InstanceObservation, InstancePhase, RunnerAvailability, RunnerBackend,
};
#[cfg(any(test, feature = "test-utils"))]
pub use backend::{FakeRunnerBackend, FakeScript, FakeTaskResult};
pub use report::{
    AttemptOutcome, CiReport, CiReportContext, CiReportTask, ExpectedReportContext,
    MAX_REPORT_BYTES, REPORT_SCHEMA_VERSION, classify_exit, validate_exit_zero_report,
};
