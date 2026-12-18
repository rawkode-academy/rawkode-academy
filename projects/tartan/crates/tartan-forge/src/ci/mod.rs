//! Native CI runner backend interface, deterministic test double, and strict report validation.

pub mod backend;
pub mod registry;
pub mod report;

pub use backend::{
    BackendError, CreateInstanceRequest, DisabledRunnerBackend, FakeRunnerBackend, FakeScript,
    FakeTaskResult, InstanceHandle, InstanceObservation, InstancePhase, RunnerBackend,
};
pub use report::{
    AttemptOutcome, CiReport, CiReportContext, CiReportTask, ExpectedReportContext,
    MAX_REPORT_BYTES, REPORT_SCHEMA_VERSION, classify_exit, validate_exit_zero_report,
};
