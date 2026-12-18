//! Periodic orphan sweeper for Tartan-managed ephemeral CI runner instances.
//!
//! Lists every live compute instance owned by this forge (`RunnerBackend::list_managed`), checks
//! the authoritative `CiLedger` actor for each instance's `attempt_id`, and destroys any instance
//! whose attempt is unknown, terminal, or past its deadline.

use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use rivetkit::client::Client;
use tartan_forge::ci::{InstanceHandle, RunnerBackend};
use tartan_forge::{Clock, GetCiRun, ci_ledger_handle};
use tokio_util::sync::CancellationToken;

/// Default interval between periodic orphan-reaping sweeps (60 seconds).
pub const DEFAULT_ORPHAN_SWEEP_INTERVAL: Duration = Duration::from_secs(60);
/// Extra grace buffer past `default_deadline_secs` before reaping an instance whose ledger RPC
/// could not be reached.
const UNREACHABLE_LEDGER_GRACE_MS: i64 = 60_000;

/// One orphaned runner instance destroyed during a sweep.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReapedOrphan {
    /// Destroyed backend instance id.
    pub instance_id: String,
    /// Attempt id label on the instance (may be empty if unlabeled).
    pub attempt_id: String,
    /// Reason the instance was classified as an orphan.
    pub reason: String,
}

/// Summary of one [`sweep_orphans_once`] pass.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OrphanSweepReport {
    /// Total managed instances returned by `list_managed()`.
    pub scanned: usize,
    /// Orphaned instances successfully reaped.
    pub reaped: Vec<ReapedOrphan>,
    /// Instances skipped because a transient error prevented deciding or reaping.
    pub skipped_on_error: usize,
}

/// Runs a single orphan sweep against `backend` using `CiLedger` as the source of truth.
#[tracing::instrument(
    skip(backend, client, clock),
    fields(
        backend = backend.name(),
        default_deadline_secs,
        scanned = tracing::field::Empty,
        reaped = tracing::field::Empty,
        skipped_on_error = tracing::field::Empty,
    )
)]
pub async fn sweep_orphans_once(
    backend: &dyn RunnerBackend,
    client: &Client,
    clock: &dyn Clock,
    default_deadline_secs: u64,
) -> Result<OrphanSweepReport> {
    let managed = backend.list_managed().await?;
    let now_ms = clock.now_ms();
    let mut report = OrphanSweepReport {
        scanned: managed.len(),
        reaped: Vec::new(),
        skipped_on_error: 0,
    };

    for handle in managed {
        match classify_orphan(&handle, client, now_ms, default_deadline_secs).await {
            OrphanDecision::Keep => {}
            OrphanDecision::SkipOnError => {
                report.skipped_on_error += 1;
            }
            OrphanDecision::Reap(reason) => match backend.reap(&handle.instance_id).await {
                Ok(()) => {
                    tartan_telemetry::metrics().record_ci_sweeper_reaped(1, "orphan");
                    tracing::info!(
                        instance_id = %handle.instance_id,
                        attempt_id = %handle.attempt_id,
                        run_id = %handle.run_id,
                        repo_id = %handle.repo_id,
                        %reason,
                        "reaped orphaned CI runner instance"
                    );
                    report.reaped.push(ReapedOrphan {
                        instance_id: handle.instance_id,
                        attempt_id: handle.attempt_id,
                        reason,
                    });
                }
                Err(error) => {
                    tracing::warn!(
                        instance_id = %handle.instance_id,
                        attempt_id = %handle.attempt_id,
                        %error,
                        "failed to reap orphaned CI runner instance; will retry on next sweep"
                    );
                    report.skipped_on_error += 1;
                }
            },
        }
    }

    let span = tracing::Span::current();
    span.record("scanned", report.scanned as u64);
    span.record("reaped", report.reaped.len() as u64);
    span.record("skipped_on_error", report.skipped_on_error as u64);

    Ok(report)
}

/// Spawns a periodic background task running [`sweep_orphans_once`] every `interval` until
/// `shutdown` is cancelled.
pub fn spawn_orphan_sweeper(
    backend: Arc<dyn RunnerBackend>,
    client: Client,
    clock: Arc<dyn Clock>,
    default_deadline_secs: u64,
    interval: Duration,
    shutdown: CancellationToken,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(interval);
        // Avoid colliding with actor startup on t=0; first tick fires after `interval`.
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        ticker.tick().await;

        loop {
            tokio::select! {
                () = shutdown.cancelled() => {
                    tracing::debug!("CI orphan sweeper shutting down");
                    break;
                }
                _ = ticker.tick() => {
                    match sweep_orphans_once(
                        backend.as_ref(),
                        &client,
                        clock.as_ref(),
                        default_deadline_secs,
                    ).await {
                        Ok(report) => {
                            if !report.reaped.is_empty() || report.skipped_on_error > 0 {
                                tracing::info!(
                                    scanned = report.scanned,
                                    reaped = report.reaped.len(),
                                    skipped_on_error = report.skipped_on_error,
                                    "CI orphan sweep completed"
                                );
                            }
                        }
                        Err(error) => {
                            tracing::warn!(%error, "CI orphan sweep failed");
                        }
                    }
                }
            }
        }
    })
}

enum OrphanDecision {
    Keep,
    Reap(String),
    SkipOnError,
}

async fn classify_orphan(
    handle: &InstanceHandle,
    client: &Client,
    now_ms: i64,
    default_deadline_secs: u64,
) -> OrphanDecision {
    if handle.repo_id.trim().is_empty()
        || handle.run_id.trim().is_empty()
        || handle.attempt_id.trim().is_empty()
    {
        return OrphanDecision::Reap("missing Tartan repo/run/attempt labels".to_owned());
    }

    if let Some(deadline_at_ms) = handle.deadline_at_ms
        && now_ms >= deadline_at_ms
    {
        return OrphanDecision::Reap("instance exceeded backend deadline_at".to_owned());
    }

    let ledger = match ci_ledger_handle(client, &handle.repo_id, handle.pool.clone()) {
        Ok(h) => h,
        Err(error) => {
            tracing::warn!(
                repo_id = %handle.repo_id,
                pool = ?handle.pool,
                instance_id = %handle.instance_id,
                %error,
                "could not open CiLedger handle during orphan sweep"
            );
            return fallback_expired_decision(handle, now_ms, default_deadline_secs);
        }
    };

    match ledger
        .send(GetCiRun {
            run_id: handle.run_id.clone(),
        })
        .await
    {
        Ok(None) => OrphanDecision::Reap(format!("unknown run_id {}", handle.run_id)),
        Ok(Some(detail)) => {
            let Some(attempt) = detail
                .attempts
                .iter()
                .find(|a| a.attempt_id == handle.attempt_id)
            else {
                return OrphanDecision::Reap(format!("unknown attempt_id {}", handle.attempt_id));
            };

            if !is_active_attempt_state(&attempt.state) {
                return OrphanDecision::Reap(format!(
                    "attempt {} is terminal ({})",
                    attempt.attempt_id, attempt.state
                ));
            }

            if let Some(expected_instance_id) = attempt.instance_id.as_deref()
                && expected_instance_id != handle.instance_id
            {
                return OrphanDecision::Reap(format!(
                    "attempt {} is bound to instance {} rather than {}",
                    attempt.attempt_id, expected_instance_id, handle.instance_id
                ));
            }

            let start_ms = attempt.dispatched_at_ms.unwrap_or(attempt.created_at_ms);
            let deadline_ms = i64::try_from(detail.run.deadline_secs)
                .unwrap_or(900)
                .saturating_mul(1000);
            if now_ms >= start_ms.saturating_add(deadline_ms) {
                return OrphanDecision::Reap(format!(
                    "attempt {} exceeded {}s deadline",
                    attempt.attempt_id, detail.run.deadline_secs
                ));
            }

            OrphanDecision::Keep
        }
        Err(error) => {
            tracing::warn!(
                repo_id = %handle.repo_id,
                run_id = %handle.run_id,
                instance_id = %handle.instance_id,
                %error,
                "CiLedger query failed during orphan sweep"
            );
            fallback_expired_decision(handle, now_ms, default_deadline_secs)
        }
    }
}

fn fallback_expired_decision(
    handle: &InstanceHandle,
    now_ms: i64,
    default_deadline_secs: u64,
) -> OrphanDecision {
    let max_age_ms = i64::try_from(default_deadline_secs)
        .unwrap_or(900)
        .saturating_mul(1000)
        .saturating_add(UNREACHABLE_LEDGER_GRACE_MS);
    if now_ms >= handle.created_at_ms.saturating_add(max_age_ms) {
        OrphanDecision::Reap(
            "instance exceeded fallback deadline while ledger unreachable".to_owned(),
        )
    } else {
        OrphanDecision::SkipOnError
    }
}

fn is_active_attempt_state(state: &str) -> bool {
    matches!(state, "queued" | "dispatching" | "running" | "cancelling")
}
