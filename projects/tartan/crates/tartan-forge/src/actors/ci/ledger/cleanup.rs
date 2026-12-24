//! Retrying external work after a committed transition. No runner or
//! registry calls occur inside the transaction that records the work.

use super::*;

impl CiLedger {
    pub(super) async fn try_promote_pending(
        &self,
        ctx: &Ctx<Self>,
        attempt_id: &str,
        head_sha: &str,
    ) {
        match self.promote_images(ctx, attempt_id, head_sha).await {
            Ok(()) => {
                let _ = ctx
                    .sql()
                    .execute(
                        "DELETE FROM ci_pending_promotions WHERE attempt_id = ?",
                        Some(vec![param_text(attempt_id)]),
                    )
                    .await;
            }
            Err(error) => {
                tracing::warn!(
                    repo_id = %self.repo_id,
                    attempt_id = %attempt_id,
                    error = %error,
                    "could not promote the attempt's images; queued in ci_pending_promotions for retry"
                );
                let _ = ctx
                    .sql()
                    .execute(
                        "UPDATE ci_pending_promotions
                         SET attempts = attempts + 1, last_error = ?
                         WHERE attempt_id = ?",
                        Some(vec![
                            param_optional_text(Some(error.to_string())),
                            param_text(attempt_id),
                        ]),
                    )
                    .await;
            }
        }
    }

    /// Promotes each image the attempt pushed under its quarantine name, tagged with the head
    /// commit and annotated with it as its revision, to the same name without the
    /// `ci/<attempt_id>` prefix. Runs only after the attempt passed and its check was updated,
    /// so a stale or failed attempt never reaches a real tag.
    async fn promote_images(
        &self,
        ctx: &Ctx<Self>,
        attempt_id: &str,
        head_sha: &str,
    ) -> Result<()> {
        let client = ctx.client()?;
        let repo = repo_handle(&client, &self.repo_id, self.pool(ctx))?;
        let quarantine = crate::ci::registry::quarantine_name(attempt_id);
        let tagged = repo
            .send(ListOciTagged {
                prefix: quarantine,
                tag: head_sha.to_owned(),
            })
            .await?;
        for (name, digest) in tagged {
            let Some(target) = crate::ci::registry::promoted_name(attempt_id, &name) else {
                continue;
            };
            if crate::ci::registry::is_quarantine(&target) {
                continue;
            }
            let annotations = manifest_annotations(&digest).await?;
            let revision = annotations
                .get(crate::ci::registry::REVISION_ANNOTATION)
                .map(String::as_str);
            if revision != Some(head_sha) {
                tracing::warn!(
                    attempt_id = %attempt_id,
                    image = %name,
                    "not promoting an image whose revision annotation is not the head commit"
                );
                continue;
            }
            repo.send(PromoteOciImage {
                from: name,
                to: target,
                tag: head_sha.to_owned(),
                digest,
                annotations,
                pusher: format!("ci:{attempt_id}"),
            })
            .await?;
        }
        Ok(())
    }

    pub(super) async fn finish_cleanup(
        &self,
        ctx: &Ctx<Self>,
        attempt: &ActiveAttemptRow,
    ) -> Result<()> {
        if let Some(instance) = &attempt.instance_id {
            self.reap_and_release(
                ctx,
                instance,
                &attempt.run_id,
                &attempt.attempt_id,
                &attempt.lease_token,
            )
            .await
        } else {
            self.release_slot(ctx, &attempt.lease_token).await;
            Ok(())
        }
    }

    /// Every caller has a durable cleanup row. Keep it until the backend
    /// confirms absence and the control actor acknowledges release.
    async fn reap_and_release(
        &self,
        ctx: &Ctx<Self>,
        instance_id: &str,
        run_id: &str,
        attempt_id: &str,
        lease_token: &str,
    ) -> Result<()> {
        let control = ci_control_handle(&ctx.client()?)?;
        match services()?.ci_runner.reap(instance_id).await {
            Ok(()) | Err(BackendError::NotFound(_)) => {
                control
                    .send(ReleaseCiSlot {
                        lease_token: lease_token.to_owned(),
                    })
                    .await?;
                ctx.sql()
                    .execute(
                        "DELETE FROM ci_pending_reaps WHERE instance_id = ? AND lease_token = ?",
                        Some(vec![param_text(instance_id), param_text(lease_token)]),
                    )
                    .await?;
            }
            Err(error) => {
                tracing::warn!(
                    repo_id = %self.repo_id, %attempt_id, %instance_id, %error,
                    "runner destruction unconfirmed, retaining capacity"
                );
                control
                    .send(crate::actors::ci::control::RetainCleanupSlot {
                        slot: AcquireCiSlot {
                            repo_id: self.repo_id.clone(),
                            run_id: run_id.to_owned(),
                            attempt_id: attempt_id.to_owned(),
                            lease_token: lease_token.to_owned(),
                            lease_ttl_ms: LEASE_TTL_MS,
                            pool: self.pool(ctx),
                        },
                    })
                    .await?;
                ctx.sql().execute(
                    "UPDATE ci_pending_reaps SET last_error = ? WHERE instance_id = ? AND lease_token = ?",
                    Some(vec![param_text(error.to_string()), param_text(instance_id), param_text(lease_token)]),
                ).await?;
            }
        }
        Ok(())
    }

    pub(super) async fn reconcile_pending_reaps(&self, ctx: &Ctx<Self>) -> Result<()> {
        let rows = ctx
            .sql()
            .query(
                "SELECT p.instance_id, p.attempt_id, p.lease_token, a.run_id
             FROM ci_pending_reaps p JOIN ci_attempts a ON a.attempt_id = p.attempt_id
             ORDER BY p.created_at_ms ASC",
                None,
            )
            .await?;
        let mut failure = None;
        for row in &rows.rows {
            let instance = text(row, 0)?;
            let attempt = text(row, 1)?;
            let token = text(row, 2)?;
            let run = text(row, 3)?;
            if let Err(error) = self
                .reap_and_release(ctx, &instance, &run, &attempt, &token)
                .await
            {
                tracing::warn!(repo_id = %self.repo_id, %instance, %error, "cleanup will retry");
                failure = Some(error);
            }
        }
        if let Some(error) = failure {
            return Err(error);
        }
        Ok(())
    }

    pub(super) async fn reconcile_pending_promotions(&self, ctx: &Ctx<Self>) -> Result<()> {
        let rows = ctx
            .sql()
            .query(
                "SELECT attempt_id, head_sha FROM ci_pending_promotions
                 WHERE attempts < ?
                 ORDER BY created_at_ms ASC",
                Some(vec![param_integer(MAX_PROMOTION_RETRIES)]),
            )
            .await?;
        for row in &rows.rows {
            let attempt_id = text(row, 0)?;
            let head_sha = text(row, 1)?;
            self.try_promote_pending(ctx, &attempt_id, &head_sha).await;
        }
        Ok(())
    }
}
