//! Strict schema v1 validation for CI reports produced by `cuenv ci` (`PipelineReport`).
//!
//! Exit code 0 is never trusted on its own: a missing, oversized (> 1 MiB), corrupt,
//! unsupported-version, mismatched, or contradictory report always yields `report_invalid`,
//! failing the check.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Maximum accepted report payload size (1 MiB).
pub const MAX_REPORT_BYTES: usize = 1024 * 1024;
/// Supported CI report schema version.
pub const REPORT_SCHEMA_VERSION: &str = "1";

/// Structured CI report emitted by `cuenv ci` (`schema_version == "1"`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CiReport {
    /// Report schema version; must equal `"1"`.
    pub schema_version: String,
    /// Stable cuenv project name (`config.name`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_name: Option<String>,
    /// Pipeline name executed.
    pub pipeline: String,
    /// Task selection mode (`"executed"` or `"no_affected_tasks"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selection: Option<String>,
    /// Overall pipeline status (`"success"`, `"failed"`, `"partial"`, `"pending"`).
    pub status: String,
    /// Execution context that must match the ledger's run record.
    pub context: CiReportContext,
    /// Executed tasks and their individual statuses.
    #[serde(default)]
    pub tasks: Vec<CiReportTask>,
}

/// Execution context inside [`CiReport`] (matching `cuenv_ci::report::ContextReport`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CiReportContext {
    /// Full lowercase Git commit SHA executed.
    pub sha: String,
    /// Optional base commit SHA used for affected-task computation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_sha: Option<String>,
    /// Present when the runner had no base commit for affected-task selection.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub no_base: Option<String>,
    /// Run/attempt correlation metadata (`run_id`, `attempt_id`).
    #[serde(default)]
    pub metadata: BTreeMap<String, Value>,
}

/// One task entry inside [`CiReport`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CiReportTask {
    /// Task name.
    pub name: String,
    /// Task status (`"success"`, `"cached"`, `"skipped"`, `"failed"`).
    pub status: String,
    /// Optional task duration in milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
}

/// Ledger-side expected values that a runner report must match exactly.
#[derive(Clone, Copy, Debug)]
pub struct ExpectedReportContext<'a> {
    /// Expected `context.metadata["run_id"]`.
    pub run_id: &'a str,
    /// Expected `context.metadata["attempt_id"]`.
    pub attempt_id: &'a str,
    /// Expected `context.sha` (full lowercase hex).
    pub head_sha: &'a str,
    /// Expected `context.base_sha` when present in the report.
    pub base_sha: Option<&'a str>,
    /// Present when the ledger run had no base commit.
    pub no_base_reason: Option<&'a str>,
    /// Expected `project_name`.
    pub project_name: &'a str,
    /// Expected `pipeline`.
    pub pipeline_name: &'a str,
}

/// Terminal classification of a CI attempt after observing its exit and validating any report.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AttemptOutcome {
    /// Exit 0 with valid, matching report executing at least one task without failures.
    Passed {
        /// Human-readable summary.
        summary: String,
    },
    /// Exit 0 with valid, matching report explicitly reporting `selection == "no_affected_tasks"`,
    /// empty `tasks`, and `context.no_base.is_none()`.
    PassedNoWork {
        /// Human-readable summary.
        summary: String,
    },
    /// No machine ran: nothing the run reads has changed since the commit it is compared with.
    Unneeded {
        /// Human-readable summary.
        summary: String,
    },
    /// Exit 0 whose report was missing, oversized, corrupt, unsupported, mismatched, or
    /// contradictory. Fails the check.
    ReportInvalid {
        /// Reason the report failed validation.
        reason: String,
    },
    /// Runner exited with a non-zero exit code.
    Failed {
        /// Non-zero exit code.
        exit_code: i32,
        /// Human-readable summary.
        summary: String,
    },
    /// Attempt exceeded its deadline.
    TimedOut {
        /// Timeout detail.
        reason: String,
    },
    /// Attempt was cancelled before completion.
    Cancelled {
        /// Cancellation detail.
        reason: String,
    },
    /// Runner backend / infrastructure error (quota, lost instance, dispatch failure).
    InfraError {
        /// Infrastructure failure detail.
        reason: String,
    },
}

impl AttemptOutcome {
    /// Canonical persisted state string for `ci_attempts.state`, `ci_runs.state`, and `ci_checks.state`.
    pub fn state_str(&self) -> &'static str {
        match self {
            Self::Passed { .. } => "passed",
            Self::PassedNoWork { .. } | Self::Unneeded { .. } => "passed_no_work",
            Self::ReportInvalid { .. } => "report_invalid",
            Self::Failed { .. } => "failed",
            Self::TimedOut { .. } => "timed_out",
            Self::Cancelled { .. } => "cancelled",
            Self::InfraError { .. } => "infra_error",
        }
    }

    /// Short human-readable summary.
    pub fn summary(&self) -> &str {
        match self {
            Self::Passed { summary }
            | Self::PassedNoWork { summary }
            | Self::Unneeded { summary }
            | Self::Failed { summary, .. } => summary,
            Self::ReportInvalid { reason }
            | Self::TimedOut { reason }
            | Self::Cancelled { reason }
            | Self::InfraError { reason } => reason,
        }
    }

    /// Optional failure reason for non-passing outcomes.
    pub fn failure_reason(&self) -> Option<&str> {
        match self {
            Self::Passed { .. } | Self::PassedNoWork { .. } | Self::Unneeded { .. } => None,
            Self::ReportInvalid { reason }
            | Self::TimedOut { reason }
            | Self::Cancelled { reason }
            | Self::InfraError { reason } => Some(reason),
            Self::Failed { summary, .. } => Some(summary),
        }
    }
}

/// Classifies an observed runner exit into an [`AttemptOutcome`].
pub fn classify_exit(
    exit_code: i32,
    report_bytes: Option<&[u8]>,
    timed_out: bool,
    cancelled: bool,
    infra_error: Option<String>,
    expected: ExpectedReportContext<'_>,
) -> AttemptOutcome {
    if cancelled {
        return AttemptOutcome::Cancelled {
            reason: "attempt cancelled".to_owned(),
        };
    }
    if timed_out {
        return AttemptOutcome::TimedOut {
            reason: "attempt exceeded deadline".to_owned(),
        };
    }
    if let Some(reason) = infra_error {
        return AttemptOutcome::InfraError { reason };
    }
    if exit_code != 0 {
        return AttemptOutcome::Failed {
            exit_code,
            summary: format!("runner exited with code {exit_code}"),
        };
    }
    validate_exit_zero_report(report_bytes, expected)
}

/// Validates a report accompanying exit code 0 against `expected`.
pub fn validate_exit_zero_report(
    report_bytes: Option<&[u8]>,
    expected: ExpectedReportContext<'_>,
) -> AttemptOutcome {
    let invalid = |reason: String| AttemptOutcome::ReportInvalid { reason };

    let Some(bytes) = report_bytes else {
        return invalid("runner exited 0 without producing a CI report".into());
    };
    if bytes.is_empty() {
        return invalid("CI report is empty".into());
    }
    if bytes.len() > MAX_REPORT_BYTES {
        return invalid(format!(
            "CI report size ({} bytes) exceeds maximum {} bytes",
            bytes.len(),
            MAX_REPORT_BYTES
        ));
    }

    let report: CiReport = match serde_json::from_slice(bytes) {
        Ok(report) => report,
        Err(error) => return invalid(format!("corrupt CI report JSON: {error}")),
    };

    if report.schema_version != REPORT_SCHEMA_VERSION {
        return invalid(format!(
            "unsupported CI report schema_version {:?}; expected {:?}",
            report.schema_version, REPORT_SCHEMA_VERSION
        ));
    }

    if report.context.sha != expected.head_sha {
        return invalid(format!(
            "report context.sha {:?} does not match run head_sha {:?}",
            report.context.sha, expected.head_sha
        ));
    }
    if report.project_name.as_deref() != Some(expected.project_name) {
        return invalid(format!(
            "report project_name {:?} does not match run project_name {:?}",
            report.project_name, expected.project_name
        ));
    }
    if report.pipeline != expected.pipeline_name {
        return invalid(format!(
            "report pipeline {:?} does not match run pipeline_name {:?}",
            report.pipeline, expected.pipeline_name
        ));
    }
    if let Some(report_base) = report.context.base_sha.as_deref()
        && expected.base_sha != Some(report_base)
    {
        return invalid(format!(
            "report context.base_sha {:?} does not match run base_sha {:?}",
            report_base, expected.base_sha
        ));
    }

    let meta_run_id = report
        .context
        .metadata
        .get("run_id")
        .and_then(Value::as_str);
    if meta_run_id != Some(expected.run_id) {
        return invalid(format!(
            "report context.metadata.run_id {meta_run_id:?} does not match {:?}",
            expected.run_id
        ));
    }
    let meta_attempt_id = report
        .context
        .metadata
        .get("attempt_id")
        .and_then(Value::as_str);
    if meta_attempt_id != Some(expected.attempt_id) {
        return invalid(format!(
            "report context.metadata.attempt_id {meta_attempt_id:?} does not match {:?}",
            expected.attempt_id
        ));
    }

    if report.status != "success" {
        return invalid(format!(
            "contradictory report: runner exited 0 but report status is {:?}",
            report.status
        ));
    }

    if let Some(failed_task) = report.tasks.iter().find(|t| t.status == "failed") {
        return invalid(format!(
            "contradictory report: runner exited 0 but task {:?} has status \"failed\"",
            failed_task.name
        ));
    }

    let Some(selection) = report.selection.as_deref() else {
        return invalid("CI report is missing required selection field".into());
    };

    match selection {
        "no_affected_tasks" => {
            if !report.tasks.is_empty() {
                return invalid(
                    "contradictory report: selection is \"no_affected_tasks\" but tasks list is non-empty"
                        .into(),
                );
            }
            if report.context.no_base.is_some() || expected.no_base_reason.is_some() {
                return invalid(
                    "contradictory report: selection \"no_affected_tasks\" is invalid when no base commit exists"
                        .into(),
                );
            }
            AttemptOutcome::PassedNoWork {
                summary: "no affected tasks".to_owned(),
            }
        }
        "executed" => {
            if report.tasks.is_empty() {
                return invalid(
                    "contradictory report: selection \"executed\" exited 0 with zero executed tasks"
                        .into(),
                );
            }
            AttemptOutcome::Passed {
                summary: format!("{} task(s) passed", report.tasks.len()),
            }
        }
        other => invalid(format!(
            "unsupported CI report selection {other:?}; expected \"executed\" or \"no_affected_tasks\""
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const SHA: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const BASE: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    fn expected<'a>(
        base_sha: Option<&'a str>,
        no_base_reason: Option<&'a str>,
    ) -> ExpectedReportContext<'a> {
        ExpectedReportContext {
            run_id: "run_1",
            attempt_id: "att_1",
            head_sha: SHA,
            base_sha,
            no_base_reason,
            project_name: "web",
            pipeline_name: "ci",
        }
    }

    fn valid_pass_bytes() -> Vec<u8> {
        serde_json::to_vec(&json!({
            "schema_version": "1",
            "version": "0.91.0",
            "project": "apps/web",
            "project_name": "web",
            "pipeline": "ci",
            "selection": "executed",
            "status": "success",
            "context": {
                "provider": "context_file",
                "event": "push",
                "ref_name": "refs/heads/main",
                "sha": SHA,
                "base_sha": BASE,
                "changed_files": ["apps/web/src/main.rs"],
                "metadata": {
                    "run_id": "run_1",
                    "attempt_id": "att_1",
                },
            },
            "tasks": [
                {"name": "test", "status": "success", "duration_ms": 120},
            ],
        }))
        .expect("json")
    }

    #[test]
    fn accepts_valid_pass_and_explicit_passed_no_work() {
        let pass = validate_exit_zero_report(Some(&valid_pass_bytes()), expected(Some(BASE), None));
        assert_eq!(pass.state_str(), "passed");

        let no_work_bytes = serde_json::to_vec(&json!({
            "schema_version": "1",
            "project_name": "web",
            "pipeline": "ci",
            "selection": "no_affected_tasks",
            "status": "success",
            "context": {
                "sha": SHA,
                "base_sha": BASE,
                "metadata": {
                    "run_id": "run_1",
                    "attempt_id": "att_1",
                },
            },
            "tasks": [],
        }))
        .expect("json");
        let no_work = validate_exit_zero_report(Some(&no_work_bytes), expected(Some(BASE), None));
        assert_eq!(no_work.state_str(), "passed_no_work");
    }

    #[test]
    fn rejects_missing_oversized_corrupt_mismatched_and_contradictory_reports() {
        // Missing.
        assert_eq!(
            validate_exit_zero_report(None, expected(Some(BASE), None)).state_str(),
            "report_invalid"
        );
        // Oversized.
        let huge = vec![b' '; MAX_REPORT_BYTES + 1];
        assert_eq!(
            validate_exit_zero_report(Some(&huge), expected(Some(BASE), None)).state_str(),
            "report_invalid"
        );
        // Corrupt JSON.
        assert_eq!(
            validate_exit_zero_report(Some(b"{not json"), expected(Some(BASE), None)).state_str(),
            "report_invalid"
        );
        // Unsupported schema version.
        let v2 = serde_json::to_vec(&json!({
            "schema_version": "2",
            "project_name": "web",
            "pipeline": "ci",
            "selection": "executed",
            "status": "success",
            "context": {"sha": SHA, "metadata": {"run_id": "run_1", "attempt_id": "att_1"}},
            "tasks": [{"name": "test", "status": "success"}],
        }))
        .expect("json");
        assert_eq!(
            validate_exit_zero_report(Some(&v2), expected(Some(BASE), None)).state_str(),
            "report_invalid"
        );
        // Mismatched sha / project / pipeline / run_id / attempt_id.
        for bad in [
            json!({"schema_version": "1", "project_name": "web", "pipeline": "ci", "selection": "executed", "status": "success", "context": {"sha": BASE, "metadata": {"run_id": "run_1", "attempt_id": "att_1"}}, "tasks": [{"name": "t", "status": "success"}]}),
            json!({"schema_version": "1", "project_name": "other", "pipeline": "ci", "selection": "executed", "status": "success", "context": {"sha": SHA, "metadata": {"run_id": "run_1", "attempt_id": "att_1"}}, "tasks": [{"name": "t", "status": "success"}]}),
            json!({"schema_version": "1", "project_name": "web", "pipeline": "deploy", "selection": "executed", "status": "success", "context": {"sha": SHA, "metadata": {"run_id": "run_1", "attempt_id": "att_1"}}, "tasks": [{"name": "t", "status": "success"}]}),
            json!({"schema_version": "1", "project_name": "web", "pipeline": "ci", "selection": "executed", "status": "success", "context": {"sha": SHA, "metadata": {"run_id": "wrong", "attempt_id": "att_1"}}, "tasks": [{"name": "t", "status": "success"}]}),
            json!({"schema_version": "1", "project_name": "web", "pipeline": "ci", "selection": "executed", "status": "success", "context": {"sha": SHA, "metadata": {"run_id": "run_1", "attempt_id": "wrong"}}, "tasks": [{"name": "t", "status": "success"}]}),
        ] {
            let bytes = serde_json::to_vec(&bad).expect("json");
            assert_eq!(
                validate_exit_zero_report(Some(&bytes), expected(Some(BASE), None)).state_str(),
                "report_invalid",
                "should reject mismatched {bad}"
            );
        }
        // Contradictory: no_affected_tasks with non-empty tasks, or with no_base, or failed status/task on exit 0, or empty tasks with executed.
        for contradictory in [
            json!({"schema_version": "1", "project_name": "web", "pipeline": "ci", "selection": "no_affected_tasks", "status": "success", "context": {"sha": SHA, "metadata": {"run_id": "run_1", "attempt_id": "att_1"}}, "tasks": [{"name": "t", "status": "success"}]}),
            json!({"schema_version": "1", "project_name": "web", "pipeline": "ci", "selection": "no_affected_tasks", "status": "success", "context": {"sha": SHA, "no_base": "new_ref", "metadata": {"run_id": "run_1", "attempt_id": "att_1"}}, "tasks": []}),
            json!({"schema_version": "1", "project_name": "web", "pipeline": "ci", "selection": "executed", "status": "failed", "context": {"sha": SHA, "metadata": {"run_id": "run_1", "attempt_id": "att_1"}}, "tasks": [{"name": "t", "status": "success"}]}),
            json!({"schema_version": "1", "project_name": "web", "pipeline": "ci", "selection": "executed", "status": "success", "context": {"sha": SHA, "metadata": {"run_id": "run_1", "attempt_id": "att_1"}}, "tasks": [{"name": "t", "status": "failed"}]}),
            json!({"schema_version": "1", "project_name": "web", "pipeline": "ci", "selection": "executed", "status": "success", "context": {"sha": SHA, "metadata": {"run_id": "run_1", "attempt_id": "att_1"}}, "tasks": []}),
        ] {
            let bytes = serde_json::to_vec(&contradictory).expect("json");
            assert_eq!(
                validate_exit_zero_report(Some(&bytes), expected(Some(BASE), None)).state_str(),
                "report_invalid",
                "should reject contradictory {contradictory}"
            );
        }
        // no_affected_tasks when ledger itself has no_base_reason is also contradictory.
        let no_work = serde_json::to_vec(&json!({
            "schema_version": "1",
            "project_name": "web",
            "pipeline": "ci",
            "selection": "no_affected_tasks",
            "status": "success",
            "context": {"sha": SHA, "metadata": {"run_id": "run_1", "attempt_id": "att_1"}},
            "tasks": [],
        }))
        .expect("json");
        assert_eq!(
            validate_exit_zero_report(Some(&no_work), expected(None, Some("new_ref"))).state_str(),
            "report_invalid"
        );
    }

    #[test]
    fn preserves_failed_timed_out_cancelled_and_infra_error() {
        let exp = expected(Some(BASE), None);
        assert_eq!(
            classify_exit(1, None, false, false, None, exp).state_str(),
            "failed"
        );
        assert_eq!(
            classify_exit(0, None, true, false, None, exp).state_str(),
            "timed_out"
        );
        assert_eq!(
            classify_exit(0, None, false, true, None, exp).state_str(),
            "cancelled"
        );
        assert_eq!(
            classify_exit(0, None, false, false, Some("oom".into()), exp).state_str(),
            "infra_error"
        );
    }
}
