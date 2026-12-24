//! Periodic orphan sweeper for Tartan-managed ephemeral CI runner instances.
//!
//! Lists every live compute instance owned by this forge (`RunnerBackend::list_managed`), checks
//! the authoritative `CiLedger` actor for each instance's `attempt_id`, and destroys any instance
//! whose attempt is unknown, terminal, or past its deadline.

use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use rivetkit::client::Client;
use tartan_config::deployment::MAX_CI_DEADLINE_SECS;
use tartan_forge::ci::{InstanceHandle, RunnerBackend};
use tartan_forge::{CiRunDetail, Clock, GetCiRun, ci_ledger_handle};
use tokio_util::sync::CancellationToken;

/// Default interval between periodic orphan-reaping sweeps (60 seconds).
pub const DEFAULT_ORPHAN_SWEEP_INTERVAL: Duration = Duration::from_secs(60);
/// Grace after the longest permitted attempt when neither deadline source is available.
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
    sweep_with_lookup(backend, clock, default_deadline_secs, client).await
}

/// The only ledger operation needed to reconcile one backend instance.
trait RunLookup: Sync {
    fn lookup(
        &self,
        handle: &InstanceHandle,
    ) -> impl Future<Output = Result<Option<CiRunDetail>>> + Send;
}

impl RunLookup for Client {
    async fn lookup(&self, handle: &InstanceHandle) -> Result<Option<CiRunDetail>> {
        let ledger = ci_ledger_handle(self, &handle.repo_id, handle.pool.clone())?;
        ledger
            .send(GetCiRun {
                run_id: handle.run_id.clone(),
            })
            .await
    }
}

async fn sweep_with_lookup(
    backend: &dyn RunnerBackend,
    clock: &dyn Clock,
    default_deadline_secs: u64,
    lookup: &impl RunLookup,
) -> Result<OrphanSweepReport> {
    let managed = backend.list_managed().await?;
    let now_ms = clock.now_ms();
    let mut report = OrphanSweepReport {
        scanned: managed.len(),
        reaped: Vec::new(),
        skipped_on_error: 0,
    };

    for handle in managed {
        match classify_orphan(&handle, lookup, now_ms, default_deadline_secs).await {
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
    lookup: &impl RunLookup,
    now_ms: i64,
    default_deadline_secs: u64,
) -> OrphanDecision {
    if handle.repo_id.trim().is_empty()
        || handle.run_id.trim().is_empty()
        || handle.attempt_id.trim().is_empty()
    {
        return OrphanDecision::Reap("missing Tartan repo/run/attempt labels".to_owned());
    }

    if let Some(reason) = expired_deadline(handle, now_ms, None) {
        return OrphanDecision::Reap(reason.to_owned());
    }

    match lookup.lookup(handle).await {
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
            match expired_deadline(handle, now_ms, Some(default_deadline_secs)) {
                Some(reason) => OrphanDecision::Reap(reason.to_owned()),
                None => OrphanDecision::SkipOnError,
            }
        }
    }
}

/// Only estimate an expiry on a failed lookup with no backend deadline.
/// A manual run can outlive the deployment default.
fn expired_deadline(
    handle: &InstanceHandle,
    now_ms: i64,
    unreachable_default_secs: Option<u64>,
) -> Option<&'static str> {
    if let Some(deadline) = handle.deadline_at_ms {
        return (now_ms >= deadline).then_some("instance exceeded backend deadline_at");
    }
    let seconds = unreachable_default_secs?.max(MAX_CI_DEADLINE_SECS);
    let max_age = i64::try_from(seconds)
        .unwrap_or(i64::MAX)
        .saturating_mul(1_000)
        .saturating_add(UNREACHABLE_LEDGER_GRACE_MS);
    (now_ms >= handle.created_at_ms.saturating_add(max_age))
        .then_some("instance exceeded fallback deadline while ledger unreachable")
}

fn is_active_attempt_state(state: &str) -> bool {
    matches!(state, "queued" | "dispatching" | "running" | "cancelling")
}

#[cfg(test)]
mod tests {
    use super::*;
    use tartan_forge::ci::{CreateInstanceRequest, FakeRunnerBackend};

    #[derive(Debug)]
    struct At(i64);

    impl Clock for At {
        fn now_ms(&self) -> i64 {
            self.0
        }
    }

    #[derive(Default)]
    struct Unavailable(std::sync::atomic::AtomicUsize);

    impl RunLookup for Unavailable {
        async fn lookup(&self, _: &InstanceHandle) -> Result<Option<CiRunDetail>> {
            self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            anyhow::bail!("unavailable")
        }
    }

    #[test]
    fn missing_deadline_waits_for_the_longest_allowed_run_and_grace() {
        let handle = InstanceHandle {
            instance_id: "runner".into(),
            run_id: "run".into(),
            repo_id: "repo".into(),
            attempt_id: "attempt".into(),
            pool: None,
            created_at_ms: 120_000,
            deadline_at_ms: None,
        };
        let cutoff = handle.created_at_ms
            + i64::try_from(MAX_CI_DEADLINE_SECS).expect("fits") * 1_000
            + UNREACHABLE_LEDGER_GRACE_MS;
        assert_eq!(expired_deadline(&handle, cutoff, None), None);
        assert_eq!(expired_deadline(&handle, cutoff - 1, Some(900)), None);
        assert!(expired_deadline(&handle, cutoff, Some(900)).is_some());
    }

    #[tokio::test]
    async fn a_lookup_failure_never_shortens_the_runners_deadline() -> Result<()> {
        let backend = FakeRunnerBackend::new();
        let ledger = Unavailable::default();
        let handle = backend
            .create(&CreateInstanceRequest {
                repo_id: "repo".into(),
                run_id: "run".into(),
                attempt_id: "attempt".into(),
                attempt_number: 1,
                project_name: "project".into(),
                project_root: ".".into(),
                pipeline_name: "test".into(),
                clone_url: String::new(),
                ref_name: String::new(),
                event: "manual".into(),
                head_sha: "a".repeat(40),
                base_sha: None,
                no_base_reason: Some("manual".into()),
                runner_image: "runner".into(),
                cuenv_pin: "test".into(),
                trust_tier: "test".into(),
                deadline_secs: 1_800,
                lease_token: "lease".into(),
                pool: None,
                runner_result: None,
                extra_hosts: Default::default(),
                inputs: Default::default(),
            })
            .await?;
        let deadline = handle
            .deadline_at_ms
            .expect("fake records the backend deadline");
        for now in [handle.created_at_ms + 1_020_000, deadline - 1] {
            let report = sweep_with_lookup(&backend, &At(now), 900, &ledger).await?;
            assert_eq!(report.skipped_on_error, 1);
            assert!(backend.reaped_instances().is_empty());
        }
        for now in [deadline, deadline + 1] {
            assert!(expired_deadline(&handle, now, Some(900)).is_some());
        }
        let report = sweep_with_lookup(&backend, &At(deadline), 900, &ledger).await?;
        assert_eq!(
            ledger.0.load(std::sync::atomic::Ordering::Relaxed),
            2,
            "skip lookups for expired runners"
        );
        assert_eq!(report.reaped.len(), 1);
        assert_eq!(backend.reaped_instances(), vec![handle.instance_id]);
        Ok(())
    }
}
