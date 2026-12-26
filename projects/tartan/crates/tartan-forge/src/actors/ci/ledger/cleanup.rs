//! Retrying external work after a committed transition. No runner or
//! registry calls occur inside the transaction that records the work.

use super::*;
use crate::actors::oci::{MoveReleaseTag, MoveReleaseTagReply};
use crate::ci::registry::{IMAGES_ANNOTATION, listed_images};

/// What an attempt that passed releases.
struct Release {
    tags: BTreeSet<ReleaseTag>,
    /// Its place among the attempts that passed with a release tag.
    order: i64,
    run_id: String,
}

impl CiLedger {
    pub(super) async fn try_promote_pending(
        &self,
        ctx: &Ctx<Self>,
        attempt_id: &str,
        head_sha: &str,
    ) {
        match self.promote_images(ctx, attempt_id, head_sha).await {
            Ok(note) => {
                self.note_release(ctx, attempt_id, note).await;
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
                if !matches!(self.release_of(ctx, attempt_id).await, Ok(None)) {
                    let note = "The release tag has not moved yet: its images could not be stored";
                    self.note_release(ctx, attempt_id, Some(note.to_owned()))
                        .await;
                }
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
    /// so a stale or failed attempt never reaches a real tag. Then moves the attempt's release
    /// tags, and says why one can't move.
    async fn promote_images(
        &self,
        ctx: &Ctx<Self>,
        attempt_id: &str,
        head_sha: &str,
    ) -> Result<Option<String>> {
        let client = ctx.client()?;
        let repo = repo_handle(&client, &self.repo_id, self.pool(ctx))?;
        let quarantine = crate::ci::registry::quarantine_name(attempt_id);
        let tagged = repo
            .send(ListOciTagged {
                prefix: quarantine,
                tag: head_sha.to_owned(),
            })
            .await?;
        let mut promoted = BTreeMap::new();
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
                to: target.clone(),
                tag: head_sha.to_owned(),
                digest: digest.clone(),
                annotations: annotations.clone(),
                pusher: format!("ci:{attempt_id}"),
            })
            .await?;
            promoted.insert(target, (digest, annotations));
        }
        let Some(release) = self.release_of(ctx, attempt_id).await? else {
            return Ok(None);
        };
        let mut notes = Vec::new();
        for tag in release.tags {
            let label = format!("{}:{}", tag.image, tag.tag);
            let Some((digest, annotations)) = promoted.get(&tag.image) else {
                notes.push(format!(
                    "{label} did not move: the run pushed no such image"
                ));
                continue;
            };
            let Some(images) = annotations.get(IMAGES_ANNOTATION) else {
                notes.push(format!(
                    "{label} did not move: the image has no annotation {IMAGES_ANNOTATION}"
                ));
                continue;
            };
            let Some(images) = listed_images(images) else {
                notes.push(format!(
                    "{label} did not move: {IMAGES_ANNOTATION} must list images as name@sha256:…"
                ));
                continue;
            };
            let moved = repo
                .send(MoveReleaseTag {
                    release: tag,
                    digest: digest.clone(),
                    images,
                    order: release.order,
                    run_id: release.run_id.clone(),
                    attempt_id: attempt_id.to_owned(),
                })
                .await?;
            match moved {
                MoveReleaseTagReply::Moved { .. } => {}
                MoveReleaseTagReply::Missing(missing) => notes.push(format!(
                    "{label} did not move: the registry does not hold {}",
                    missing.join(", ")
                )),
                MoveReleaseTagReply::Late => {
                    notes.push(format!("{label} did not move: a later release has it"));
                }
            }
        }
        Ok((!notes.is_empty()).then(|| notes.join(". ")))
    }

    /// The release tags of an attempt that passed, `None` when it has none.
    async fn release_of(&self, ctx: &Ctx<Self>, attempt_id: &str) -> Result<Option<Release>> {
        let rows = ctx
            .sql()
            .query(
                "SELECT release_tags, release_order, run_id FROM ci_attempts
                 WHERE attempt_id = ? AND release_tags IS NOT NULL AND release_order IS NOT NULL",
                Some(vec![param_text(attempt_id)]),
            )
            .await?;
        rows.rows
            .first()
            .map(|row| {
                Ok(Release {
                    tags: serde_json::from_str(&text(row, 0)?)?,
                    order: integer(row, 1)?,
                    run_id: text(row, 2)?,
                })
            })
            .transpose()
    }

    /// Shows on the attempt why a release tag didn't move, or no longer does.
    async fn note_release(&self, ctx: &Ctx<Self>, attempt_id: &str, note: Option<String>) {
        let source = self.source();
        let attempt = attempt_id.to_owned();
        let noted = crate::sql::run_tx(ctx.sql(), "note_release", move |tx| async move {
            let changed = tx
                .execute(
                    "UPDATE ci_attempts SET release_note = ?1, updated_at_ms = ?2
                     WHERE attempt_id = ?3 AND release_note IS NOT ?1 RETURNING run_id",
                    Some(vec![
                        param_optional_text(note.clone()),
                        param_integer(now_ms()),
                        param_text(attempt.as_str()),
                    ]),
                )
                .await?;
            if let Some(row) = changed.rows.first() {
                Self::append_run_snapshot(&tx, &source, &text(row, 0)?).await?;
            }
            Ok(!changed.rows.is_empty())
        })
        .await;
        match noted {
            Ok(true) => self.outbox.flush_later(ctx, SubscriberSource::Forge),
            Ok(false) => {}
            Err(error) => {
                tracing::warn!(%attempt_id, %error, "could not say what became of a release tag");
            }
        }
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
