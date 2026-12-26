//! Transactional snapshots and terminal state. Promotion only follows the
//! commit of the fenced outcome and its durable cleanup records.

use super::*;

impl CiLedger {
    /// Appends `ci.run.updated` in `tx`: the run and its attempts as readers see them
    /// ([`CiRunDetail::redacted`]), after every change to either, so a subscriber such as a
    /// build extension can keep its own copy of every run.
    pub(in super::super) async fn append_run_snapshot(
        tx: &SqliteTransaction,
        source: &str,
        run_id: &str,
    ) -> Result<()> {
        if let Some(detail) = Self::load_run_detail_tx(tx, run_id).await? {
            append(
                tx,
                source,
                "ci.run.updated",
                serde_json::to_value(detail.redacted())?,
            )
            .await?;
        }
        Ok(())
    }

    /// Commits a terminal attempt outcome and enforces 4-way stale-success fencing on `ci_checks`:
    /// 1. `ci_attempts.lease_token == attempt.lease_token`
    /// 2. `ci_checks.head_sha == run.head_sha`
    /// 3. `ci_checks.active_run_id == run.run_id`
    /// 4. `attempt.attempt_number == run.latest_attempt`
    #[allow(clippy::too_many_arguments)]
    pub(in super::super) async fn commit_attempt_outcome(
        &self,
        ctx: &Ctx<Self>,
        attempt: &ActiveAttemptRow,
        outcome: AttemptOutcome,
        exit_code: Option<i32>,
        report_object_key: Option<String>,
        report_sha256: Option<String>,
        diagnostics: Option<&ExitDiagnostics>,
    ) -> Result<bool> {
        let source = self.source();
        let repo_id = self.repo_id.clone();
        let attempt_id_for_promo = attempt.attempt_id.clone();
        let trusted = attempt.trust_tier != UNTRUSTED_TIER;
        let head_sha_for_promo = attempt.head_sha.clone();
        let dispatched_at_ms = attempt.dispatched_at_ms;
        let attempt = attempt.clone();
        let states = match outcome {
            // An answer that came too late changes nothing.
            AttemptOutcome::Unneeded { .. } => "state = 'queued' AND asked_until_ms > ?",
            _ => "state IN ('queued', 'dispatching', 'running', 'cancelling') AND ? IS NOT NULL",
        };
        let state_str = outcome.state_str().to_owned();
        let outcome_state = state_str.clone();
        let summary = outcome.summary().to_owned();
        let failure_reason = outcome.failure_reason().map(str::to_owned);
        let diagnostics_cloned = diagnostics.cloned();

        #[cfg(any(test, feature = "test-utils"))]
        let fault_ctx = ctx.clone();
        let (attempt_updated, check_was_updated, promotes) =
            crate::sql::run_tx(ctx.sql(), "commit_attempt_outcome", move |tx| async move {
                let now = now_ms();
                    let updated_attempt = tx
                        .execute(
                            &format!(
                                "UPDATE ci_attempts
                                 SET state = ?, exit_code = ?, report_object_key = ?,
                                     report_sha256 = ?, summary = ?, failure_reason = ?,
                                     completed_at_ms = ?, updated_at_ms = ?
                                 WHERE attempt_id = ? AND lease_token = ? AND {states}"
                            ),
                            Some(vec![
                                param_text(state_str.as_str()),
                                exit_code.map_or(rivetkit::BindParam::Null, |c| {
                                    param_integer(i64::from(c))
                                }),
                                param_optional_text(report_object_key.clone()),
                                param_optional_text(report_sha256.clone()),
                                param_optional_text(Some(summary.clone())),
                                param_optional_text(failure_reason.clone()),
                                param_integer(now),
                                param_integer(now),
                                param_text(attempt.attempt_id.as_str()),
                                param_text(attempt.lease_token.as_str()),
                                param_integer(now),
                            ]),
                        )
                        .await?;
                    if updated_attempt.changes != 1 {
                        return Ok((false, false, false));
                    }

                    // A failed insert must roll back the terminal state and
                    // events. Only acknowledge the runner after this commit.
                    if let Some(instance_id) = &attempt.instance_id {
                        #[cfg(any(test, feature = "test-utils"))]
                        crate::faults::reach(&fault_ctx, &repo_id, "ci_pending_reap_write")?;
                        tx.execute(
                            "INSERT INTO ci_pending_reaps
                             (instance_id, attempt_id, lease_token, created_at_ms)
                             VALUES (?, ?, ?, ?)",
                            Some(vec![
                                param_text(instance_id.as_str()),
                                param_text(attempt.attempt_id.as_str()),
                                param_text(attempt.lease_token.as_str()),
                                param_integer(now),
                            ]),
                        ).await?;
                    }

                    // Update ci_runs only when this attempt is still the latest attempt.
                    tx.execute(
                        "UPDATE ci_runs SET state = ?, updated_at_ms = ?
                         WHERE run_id = ? AND latest_attempt = ?",
                        Some(vec![
                            param_text(state_str.as_str()),
                            param_integer(now),
                            param_text(attempt.run_id.as_str()),
                            param_integer(i64::from(attempt.attempt_number)),
                        ]),
                    )
                    .await?;

                    append(
                        &tx,
                        &source,
                        "ci.attempt.completed",
                        json!({
                            "repo_id": repo_id,
                            "run_id": attempt.run_id,
                            "attempt_id": attempt.attempt_id,
                            "attempt_number": attempt.attempt_number,
                            "head_sha": attempt.head_sha,
                            "state": state_str,
                            "exit_code": exit_code,
                            "report_object_key": report_object_key,
                            "summary": summary,
                            "failure_reason": failure_reason,
                            "signal": diagnostics_cloned.as_ref().and_then(|d| d.signal),
                            "elapsed_ms": diagnostics_cloned.as_ref().and_then(|d| d.elapsed_ms),
                            "report_error": diagnostics_cloned.as_ref().and_then(|d| d.report_error.as_deref()),
                        }),
                    )
                    .await?;
                    Self::append_run_snapshot(&tx, &source, &attempt.run_id).await?;

                    // 4-way stale-success fence on ci_checks:
                    // - attempt.lease_token matched above (and verified inside EXISTS below)
                    // - run.head_sha == ci_checks.head_sha
                    // - run.run_id == ci_checks.active_run_id
                    // - attempt.attempt_number == run.latest_attempt
                    let check_updated = tx
                        .execute(
                            "UPDATE ci_checks
                             SET state = ?, active_attempt_id = ?, active_attempt_number = ?,
                                 report_object_key = ?, summary = ?, updated_at_ms = ?
                             WHERE ref_name = ? AND project_name = ? AND pipeline_name = ?
                               AND head_sha = ? AND active_run_id = ?
                               AND EXISTS (
                                   SELECT 1 FROM ci_runs r
                                   JOIN ci_attempts a ON a.run_id = r.run_id
                                   WHERE r.run_id = ?
                                     AND r.head_sha = ?
                                     AND r.latest_attempt = ?
                                     AND a.attempt_id = ?
                                     AND a.attempt_number = r.latest_attempt
                                     AND a.lease_token = ?
                               )",
                            Some(vec![
                                param_text(state_str.as_str()),
                                param_text(attempt.attempt_id.as_str()),
                                param_integer(i64::from(attempt.attempt_number)),
                                param_optional_text(report_object_key.clone()),
                                param_optional_text(Some(summary.clone())),
                                param_integer(now),
                                param_text(attempt.ref_name.as_str()),
                                param_text(attempt.project_name.as_str()),
                                param_text(attempt.pipeline_name.as_str()),
                                param_text(attempt.head_sha.as_str()),
                                param_text(attempt.run_id.as_str()),
                                param_text(attempt.run_id.as_str()),
                                param_text(attempt.head_sha.as_str()),
                                param_integer(i64::from(attempt.attempt_number)),
                                param_text(attempt.attempt_id.as_str()),
                                param_text(attempt.lease_token.as_str()),
                            ]),
                        )
                        .await?;

                    // A release isn't lost when a newer commit arrived while it ran, and running
                    // an earlier one again goes back to it.
                    let releases = state_str == "passed"
                        && tx
                            .execute(
                                "UPDATE ci_attempts SET release_order =
                                   (SELECT COALESCE(MAX(release_order), 0) + 1 FROM ci_attempts)
                                 WHERE attempt_id = ? AND release_tags IS NOT NULL",
                                Some(vec![param_text(attempt.attempt_id.as_str())]),
                            )
                            .await?
                            .changes
                            == 1;
                    let current = check_updated.changes == 1;
                    let promotes = state_str == "passed" && trusted && (current || releases);
                    if promotes {
                            // Durability outbox: record pending image promotion in the same
                            // transaction so crashes or transient Repo errors never strand
                            // a passed build's quarantined images.
                            tx.execute(
                                "INSERT OR IGNORE INTO ci_pending_promotions
                                 (attempt_id, head_sha, created_at_ms, attempts)
                                 VALUES (?, ?, ?, 0)",
                                Some(vec![
                                    param_text(attempt.attempt_id.as_str()),
                                    param_text(attempt.head_sha.as_str()),
                                    param_integer(now),
                                ]),
                            )
                            .await?;
                    }
                    if current {
                        append(
                            &tx,
                            &source,
                            "ci.check.updated",
                            json!({
                                "repo_id": repo_id,
                                "ref_name": attempt.ref_name,
                                "project_name": attempt.project_name,
                                "pipeline_name": attempt.pipeline_name,
                                "head_sha": attempt.head_sha,
                                "run_id": attempt.run_id,
                                "attempt_id": attempt.attempt_id,
                                "attempt_number": attempt.attempt_number,
                                "state": state_str,
                                "advisory": true,
                                "report_object_key": report_object_key,
                                "summary": summary,
                            }),
                        )
                        .await?;
                    }
                Ok((true, current, promotes))
            })
            .await?;

        if attempt_updated {
            let duration_ms = dispatched_at_ms
                .map(|start| now_ms().saturating_sub(start).max(0) as u64)
                .unwrap_or(0);
            tartan_telemetry::metrics().record_ci_attempt(
                &outcome_state,
                std::time::Duration::from_millis(duration_ms),
            );
        }

        self.outbox.flush_later(ctx, SubscriberSource::Forge);
        if promotes {
            self.try_promote_pending(ctx, &attempt_id_for_promo, &head_sha_for_promo)
                .await;
        }
        Ok(check_was_updated)
    }
}
