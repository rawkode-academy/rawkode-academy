//! Recovery after persisting a dispatch and losing the create response.
//! An inconclusive lookup must never authorize a second machine.

use super::*;

#[derive(Debug, PartialEq, Eq)]
enum Next {
    Attach(String),
    Create,
    Expire,
    RetryLookup(BackendError),
}

fn decide(
    expires_at_ms: i64,
    now_ms: i64,
    observation: Result<Option<String>, BackendError>,
) -> Next {
    match observation {
        Ok(Some(id)) => Next::Attach(id),
        Ok(None) if now_ms >= expires_at_ms => Next::Expire,
        Ok(None) => Next::Create,
        Err(error) => Next::RetryLookup(error),
    }
}

impl CiLedger {
    pub(super) async fn reconcile_dispatching(&self, ctx: &Ctx<Self>) -> Result<u32> {
        let backend = services()?.ci_runner.clone();
        let attempts = self.load_attempts_by_state(ctx, "dispatching").await?;
        for attempt in &attempts {
            let observation = backend
                .find_by_attempt(&attempt.attempt_id)
                .await
                .map(|handle| handle.map(|h| h.instance_id));
            match decide(attempt.lease_expires_at_ms, now_ms(), observation) {
                Next::Attach(instance_id) => {
                    persistence::mark_attempt_running(self, ctx, attempt, &instance_id).await?;
                }
                Next::Expire => {
                    self.fail_dispatch(
                        ctx,
                        attempt,
                        "dispatch lease expired before runner instance was found".to_owned(),
                    )
                    .await?;
                }
                Next::Create => self.recover_create(ctx, backend.as_ref(), attempt).await?,
                Next::RetryLookup(error) => {
                    tracing::warn!(repo_id = %self.repo_id, attempt_id = %attempt.attempt_id,
                        %error, "find_by_attempt failed during crash recovery, will retry");
                }
            }
        }
        Ok(u32::try_from(attempts.len())?)
    }

    async fn recover_create(
        &self,
        ctx: &Ctx<Self>,
        backend: &dyn RunnerBackend,
        attempt: &ActiveAttemptRow,
    ) -> Result<()> {
        let Some(req) = self.build_create_request(ctx, attempt).await else {
            return Ok(());
        };
        match backend.create(&req).await {
            Ok(handle) => {
                persistence::mark_attempt_running(self, ctx, attempt, &handle.instance_id).await
            }
            Err(BackendError::QuotaExceeded(msg)) => {
                self.wait_for_machine(ctx, attempt, &msg).await
            }
            Err(BackendError::Permanent(msg) | BackendError::NotFound(msg)) => {
                self.fail_dispatch(ctx, attempt, msg).await
            }
            Err(BackendError::Transient(msg)) => {
                tracing::warn!(repo_id = %self.repo_id, attempt_id = %attempt.attempt_id,
                    error = %msg, "retry create during dispatch reconciliation hit transient error");
                Ok(())
            }
            Err(BackendError::Disabled) => {
                self.fail_dispatch(ctx, attempt, "CI runner backend is disabled".to_owned())
                    .await
            }
        }
    }

    async fn fail_dispatch(
        &self,
        ctx: &Ctx<Self>,
        attempt: &ActiveAttemptRow,
        reason: String,
    ) -> Result<()> {
        self.commit_attempt_outcome(
            ctx,
            attempt,
            AttemptOutcome::InfraError { reason },
            None,
            None,
            None,
            None,
        )
        .await?;
        self.release_slot(ctx, &attempt.lease_token).await;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovery_requires_positive_evidence_of_absence_to_create() {
        let unavailable = BackendError::Transient("lookup failed".into());
        for (now, observation, expected) in [
            (99, Ok(Some("vm".into())), Next::Attach("vm".into())),
            (101, Ok(Some("vm".into())), Next::Attach("vm".into())),
            (99, Ok(None), Next::Create),
            (100, Ok(None), Next::Expire),
            (101, Ok(None), Next::Expire),
            (
                99,
                Err(unavailable.clone()),
                Next::RetryLookup(unavailable.clone()),
            ),
            (
                101,
                Err(unavailable.clone()),
                Next::RetryLookup(unavailable),
            ),
        ] {
            assert_eq!(decide(100, now, observation), expected);
        }
    }
}
