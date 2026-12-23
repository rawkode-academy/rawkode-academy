//! Native CI actors: [`CiControl`] (forge-wide admissions & concurrency leases) and [`CiLedger`]
//! (per-repository run/attempt/check ledger, dispatch, observation, and strict fencing).

pub(crate) mod control;
pub(crate) mod ledger;
mod trim;

pub use control::{
    AcquireCiSlot, CiAdmissionsStatus, CiControl, CiLeaseSlot, GetCiAdmissions, ListCiSlots,
    ReleaseCiSlot, RenewCiSlot, SetCiAdmissions, SlotAcquireResult,
};
pub use ledger::{
    CancelCiRun, CheckRegistryGrant, CiAttemptView, CiCheckView, CiLedger, CiRunDetail,
    CiRunMutationReply, CiRunSummary, DispatchCiReply, GetCiRun, HoldBuilds, IdentifyAttempt,
    IdentifyAttemptReply, IngestRefUpdate, JobIdentity, ListCiChecks, ListCiRuns,
    MAX_RUNNER_EVENTS_BATCH_BYTES, ManualDispatchCi, ReconcileCi, ReconcileSummary,
    RecordRunnerEvents, RecordRunnerResult, RerunCiRun, RunOrigin, StartCiReply, StartCiRun,
    UNTRUSTED_TIER, WakeFromRepo,
};
