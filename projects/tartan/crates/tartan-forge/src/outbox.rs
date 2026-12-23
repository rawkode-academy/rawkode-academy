//! Delivery of an actor's events to subscribers.
//!
//! Each source keeps, per subscriber, the last sequence number it delivered (`_tartan_deliveries`). A
//! flush sends every newer event that matches the subscriber's pattern through the subscriber's
//! `deliver` action and moves the cursor only once the subscriber has stored them, so delivery is
//! in order and at least once. A failed flush is retried by a scheduled `flush` action.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use anyhow::{Result, anyhow};
use rivetkit::prelude::*;
use serde::{Deserialize, Serialize};
use tokio::sync::{Mutex, MutexGuard, Semaphore};
use tokio::task::JoinSet;

use crate::actors::extension::DeliverEvents;
use crate::actors::forge::{ListScopedRecipients, RECIPIENTS_PAGE_DEFAULT};
use crate::actors::subscriber::Deliver;
use crate::clients::{existing_extension_handle, existing_subscriber_handle};
use crate::clock::{RetryBackoff, RetryPolicy};
use crate::event_log::read;
use crate::sql::{integer, now_ms, param_integer, param_text};
use crate::{EventPattern, Recipient, inbox_handle};
use tracing::Instrument as _;

/// The most events sent to a subscriber in one call.
const BATCH: u32 = 100;

/// Maximum number of recipients delivered to concurrently during a single outbox flush.
const DELIVERY_CONCURRENCY: usize = 8;

/// Delivers any events not yet delivered. Every event source handles it; the source also
/// schedules it to retry a failed delivery.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Flush {}

impl Action for Flush {
    type Output = ();

    const NAME: &'static str = "flush";
}

/// Flushes a repository and the extensions installed on `project`: the sources an installation on
/// that project receives events from. Sent when an installation's subscriptions change, so it
/// receives the history it matches without waiting for the next event.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct FlushTree {
    /// The project, `""` for the repository's own installations.
    #[serde(default)]
    pub project: String,
}

impl Action for FlushTree {
    type Output = ();

    const NAME: &'static str = "flushTree";
}

/// The delivery state of one event source.
#[derive(Debug)]
pub(crate) struct Outbox {
    source: String,
    // The repository the source belongs to, once known: the repository itself, or an extension
    // installed on it. Installations on that repository receive its events.
    repo: std::sync::Mutex<Option<String>>,
    // The project of the installation the source is, `""` for the repository's own
    // installations; the repository itself has none, and reaches every project.
    project: std::sync::Mutex<String>,
    // Where an event's data names the project it concerns (JSON pointers, the first present
    // wins), for a source whose
    // events each concern one project, like the CI ledger's runs: an installation on a project
    // then receives only that project's events. Events that name none reach every project.
    event_project: std::sync::Mutex<&'static [&'static str]>,
    // One flush at a time per source, so a subscriber sees each source's events in order.
    flushing: Mutex<()>,
    // A background flush is waiting for its turn, and will deliver what is recorded meanwhile.
    waiting: AtomicBool,
    // Shared exponential backoff + jitter + circuit breaker across consecutive failed flushes.
    backoff: std::sync::Mutex<RetryBackoff>,
}

impl Outbox {
    /// The outbox of the source named `source` (see [`crate::Envelope::source`]).
    pub(crate) fn new(source: String) -> Arc<Self> {
        Arc::new(Self {
            source,
            repo: std::sync::Mutex::new(None),
            project: std::sync::Mutex::new(String::new()),
            event_project: std::sync::Mutex::new(&[]),
            flushing: Mutex::new(()),
            waiting: AtomicBool::new(false),
            backoff: std::sync::Mutex::new(RetryBackoff::new(RetryPolicy::delivery())),
        })
    }

    /// Records the repository the source belongs to.
    pub(crate) fn set_repo(&self, repo_id: String) {
        *self
            .repo
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(repo_id);
    }

    /// Records the project of the installation the source is.
    pub(crate) fn set_project(&self, project: String) {
        *self
            .project
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = project;
    }

    /// Records where each event's data names the project it concerns: JSON pointers such as
    /// `/run/project_name`, the first present wins.
    pub(crate) fn set_event_project(&self, pointers: &'static [&'static str]) {
        *self
            .event_project
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = pointers;
    }

    /// Whether `event` goes to an installation on `project` (`""`: the repository's own): the
    /// repository's installations receive every event, a project's those that concern it or
    /// name no project.
    fn concerns(&self, data: &serde_json::Value, project: &str) -> bool {
        if project.is_empty() {
            return true;
        }
        let pointers = *self
            .event_project
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        pointers
            .iter()
            .find_map(|pointer| data.pointer(pointer).and_then(serde_json::Value::as_str))
            .is_none_or(|named| named == project)
    }

    fn project(&self) -> String {
        self.project
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    fn repo(&self) -> Option<String> {
        self.repo
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Whether events of this source go to `installation_id`, an installation on project
    /// `project` (`""`: the repository's own) of repository `repo_id`: the source belongs to
    /// that repository and is not the installation itself, so an extension that emits what it
    /// subscribes to cannot feed itself. The repository's own events reach every project; an
    /// installation's reach only the installations of its project.
    fn reaches(&self, installation_id: &str, repo_id: &str, project: &str) -> bool {
        if self.repo().as_deref() != Some(repo_id) {
            return false;
        }
        match self.source.strip_prefix("extension:") {
            None => true,
            Some(own) => own != installation_id && self.project() == project,
        }
    }

    fn source_kind(&self) -> &str {
        self.source
            .split_once(':')
            .map_or(self.source.as_str(), |(prefix, _)| prefix)
    }

    /// Flushes in the background, and schedules a retry with exponential backoff if delivery fails.
    /// Many events recorded in quick succession share the flush that has not begun yet.
    pub(crate) fn flush_later<A>(self: &Arc<Self>, ctx: &Ctx<A>, subscribers: SubscriberSource)
    where
        A: Actor + Handler<Flush>,
    {
        // A flush reads its recipients and events once it begins, so one that has not begun
        // delivers this caller's events too. A known list was read already, and may be older.
        let shared = matches!(subscribers, SubscriberSource::Forge);
        if shared && self.waiting.swap(true, Ordering::AcqRel) {
            return;
        }
        let outbox = Arc::clone(self);
        let ctx = ctx.clone();
        let parent_span = tracing::Span::current();
        ctx.clone().wait_until(
            async move {
                let flushing = outbox.flushing.lock().await;
                if shared {
                    outbox.waiting.store(false, Ordering::Release);
                }
                if let Err(error) = outbox.flush_locked(&ctx, subscribers, flushing).await {
                    tracing::warn!(source = %outbox.source, %error, "event delivery failed");
                }
            }
            .instrument(parent_span),
        );
    }

    /// Delivers every undelivered event to every scoped subscriber with bounded concurrency.
    /// Aggregates all recipient errors without overwriting earlier failures, and schedules an
    /// exponential-backoff retry (with circuit breaker) when any delivery fails.
    #[tracing::instrument(skip(self, ctx, subscribers), fields(source = %self.source))]
    pub(crate) async fn flush<A: Actor>(
        self: &Arc<Self>,
        ctx: &Ctx<A>,
        subscribers: SubscriberSource,
    ) -> Result<()> {
        let flushing = self.flushing.lock().await;
        self.flush_locked(ctx, subscribers, flushing).await
    }

    async fn flush_locked<A: Actor>(
        self: &Arc<Self>,
        ctx: &Ctx<A>,
        subscribers: SubscriberSource,
        _flushing: MutexGuard<'_, ()>,
    ) -> Result<()> {
        let result = self.flush_all_recipients(ctx, subscribers).await;
        match result {
            Ok(()) => {
                self.backoff
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .record_success();
                Ok(())
            }
            Err(error) => {
                self.schedule_retry(ctx).await;
                Err(error)
            }
        }
    }

    async fn flush_all_recipients<A: Actor>(
        self: &Arc<Self>,
        ctx: &Ctx<A>,
        subscribers: SubscriberSource,
    ) -> Result<()> {
        let mut failures: Vec<(String, anyhow::Error)> = Vec::new();
        match subscribers {
            SubscriberSource::Known(list) => {
                self.deliver_batch(ctx, list, &mut failures).await;
            }
            SubscriberSource::Forge => {
                let forge = crate::forge_handle(&ctx.client()?)?;
                let repo_id = self.repo();
                let project = self.project();
                let mut cursor = None;
                loop {
                    let page = forge
                        .send(ListScopedRecipients {
                            source: self.source.clone(),
                            repo_id: repo_id.clone(),
                            project: project.clone(),
                            cursor,
                            limit: RECIPIENTS_PAGE_DEFAULT,
                        })
                        .await?;
                    self.deliver_batch(ctx, page.recipients, &mut failures)
                        .await;
                    match page.next_cursor {
                        Some(next) => cursor = Some(next),
                        None => break,
                    }
                }
            }
        }
        aggregate_delivery_errors(&self.source, failures)
    }

    async fn deliver_batch<A: Actor>(
        self: &Arc<Self>,
        ctx: &Ctx<A>,
        recipients: Vec<Recipient>,
        failures: &mut Vec<(String, anyhow::Error)>,
    ) {
        let semaphore = Arc::new(Semaphore::new(DELIVERY_CONCURRENCY));
        let mut tasks = JoinSet::new();
        for recipient in recipients {
            let permit = match Arc::clone(&semaphore).acquire_owned().await {
                Ok(permit) => permit,
                Err(_) => break,
            };
            let outbox = Arc::clone(self);
            let ctx = ctx.clone();
            tasks.spawn(async move {
                let _permit = permit;
                let key = recipient.delivery_key();
                let outcome = outbox.deliver_to(&ctx, &recipient).await;
                (key, outcome)
            });
        }
        while let Some(joined) = tasks.join_next().await {
            match joined {
                Ok((key, Err(error))) => {
                    tracing::warn!(source = %self.source, recipient = %key, %error, "delivery failed");
                    failures.push((key, error));
                }
                Ok((_, Ok(()))) => {}
                Err(join_error) => {
                    tracing::error!(source = %self.source, %join_error, "delivery task panicked or cancelled");
                    failures.push((
                        "_task".to_owned(),
                        anyhow!("delivery task failed: {join_error}"),
                    ));
                }
            }
        }
    }

    async fn deliver_to<A: Actor>(&self, ctx: &Ctx<A>, recipient: &Recipient) -> Result<()> {
        let every: EventPattern = ">".parse()?;
        let (patterns, project) = match recipient {
            Recipient::Inbox => (std::slice::from_ref(&every), ""),
            Recipient::Store { subscriber } => (std::slice::from_ref(&subscriber.pattern), ""),
            Recipient::Installation {
                installation_id,
                patterns,
                repo_id,
                project,
                ..
            } => {
                if !self.reaches(installation_id, repo_id, project) {
                    return Ok(());
                }
                (patterns.as_slice(), project.as_str())
            }
        };
        let key = recipient.delivery_key();
        loop {
            let cursor = self.cursor(ctx, &key).await?;
            let events = read(ctx.sql(), &self.source, cursor, BATCH).await?;
            let Some(last) = events.last().map(|event| event.seq) else {
                return Ok(());
            };
            let matching: Vec<_> = events
                .into_iter()
                .filter(|event| {
                    patterns.iter().any(|pattern| pattern.matches(&event.kind))
                        && self.concerns(&event.data, project)
                })
                .collect();
            if !matching.is_empty() {
                let recipient_kind = match recipient {
                    Recipient::Inbox => "inbox",
                    Recipient::Store { .. } => "subscriber",
                    Recipient::Installation { .. } => "extension",
                };
                let delivery_span = tracing::info_span!(
                    "outbox.deliver",
                    source = %self.source,
                    recipient_kind,
                    count = matching.len(),
                );
                if tartan_telemetry::current_traceparent().is_none()
                    && let Some(event) = matching.iter().rev().find(|e| e.traceparent.is_some())
                {
                    tartan_telemetry::set_parent_from_traceparent(
                        &delivery_span,
                        event.traceparent.as_deref(),
                        event.tracestate.as_deref(),
                    );
                }
                let oldest_at_ms = matching.first().map(|e| e.at_ms);
                let client = ctx.client()?;
                async {
                    match recipient {
                        Recipient::Inbox => {
                            inbox_handle(&client)?
                                .send(Deliver {
                                    source: self.source.clone(),
                                    after: cursor,
                                    through: last,
                                    events: matching,
                                })
                                .await?;
                        }
                        Recipient::Store { subscriber } => {
                            existing_subscriber_handle(&client, subscriber.name.as_str())?
                                .send(Deliver {
                                    source: self.source.clone(),
                                    after: cursor,
                                    through: last,
                                    events: matching,
                                })
                                .await?;
                        }
                        Recipient::Installation {
                            installation_id, ..
                        } => {
                            existing_extension_handle(&client, installation_id)?
                                .send(DeliverEvents {
                                    source: self.source.clone(),
                                    events: matching,
                                })
                                .await?;
                        }
                    }
                    Ok::<(), anyhow::Error>(())
                }
                .instrument(delivery_span)
                .await?;
                if let Some(at_ms) = oldest_at_ms {
                    let lag_ms = now_ms().saturating_sub(at_ms).max(0) as u64;
                    tartan_telemetry::metrics().record_outbox_delivery_lag(
                        self.source_kind(),
                        recipient_kind,
                        Duration::from_millis(lag_ms),
                    );
                }
            }
            self.set_cursor(ctx, &key, last).await?;
        }
    }

    async fn cursor<A: Actor>(&self, ctx: &Ctx<A>, subscriber: &str) -> Result<u64> {
        let result = ctx
            .sql()
            .query(
                // An installation had a place for each of its patterns, `<key>:<pattern>`,
                // before it had one: it goes on from the earliest.
                "SELECT COALESCE(
                    (SELECT seq FROM _tartan_deliveries WHERE subscriber = ?1),
                    (SELECT MIN(seq) FROM _tartan_deliveries
                     WHERE substr(subscriber, 1, length(?1) + 1) = ?1 || ':'),
                    0)",
                Some(vec![param_text(subscriber)]),
            )
            .await?;
        match result.rows.first() {
            Some(row) => Ok(u64::try_from(integer(row, 0)?)?),
            None => Ok(0),
        }
    }

    async fn set_cursor<A: Actor>(&self, ctx: &Ctx<A>, subscriber: &str, seq: u64) -> Result<()> {
        ctx.sql()
            .execute(
                "INSERT INTO _tartan_deliveries (subscriber, seq) VALUES (?, ?)
                 ON CONFLICT (subscriber) DO UPDATE SET seq = MAX(seq, excluded.seq)",
                Some(vec![
                    param_text(subscriber),
                    param_integer(i64::try_from(seq)?),
                ]),
            )
            .await?;
        Ok(())
    }

    async fn schedule_retry<A: Actor>(&self, ctx: &Ctx<A>) {
        let (delay, failures) = {
            let mut backoff = self
                .backoff
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let delay = backoff.record_failure();
            (delay, backoff.failures())
        };
        let Some(delay) = delay else {
            tracing::error!(
                source = %self.source,
                failures,
                "outbox delivery circuit breaker tripped after repeated failures; waiting for next event or restart"
            );
            return;
        };
        tartan_telemetry::metrics().record_outbox_retry(self.source_kind());
        let scheduled = match rivetkit::action::encode_positional(&Flush {}) {
            Ok(args) => ctx.schedule().after(delay, Flush::NAME, &args).await,
            Err(error) => Err(error),
        };
        if let Err(error) = scheduled {
            tracing::error!(source = %self.source, %error, "could not schedule a delivery retry");
        }
    }
}

fn aggregate_delivery_errors(source: &str, failures: Vec<(String, anyhow::Error)>) -> Result<()> {
    if failures.is_empty() {
        return Ok(());
    }
    if failures.len() == 1 {
        let (recipient, error) = failures
            .into_iter()
            .next()
            .ok_or_else(|| anyhow!("empty"))?;
        return Err(error.context(format!("delivery from {source} to {recipient} failed")));
    }
    let summary: Vec<String> = failures
        .into_iter()
        .map(|(recipient, error)| format!("{recipient}: {error:#}"))
        .collect();
    Err(anyhow!(
        "delivery from {source} failed for {} recipients: {}",
        summary.len(),
        summary.join("; ")
    ))
}

/// Where a flush finds the subscribers.
#[derive(Clone, Debug)]
pub(crate) enum SubscriberSource {
    /// Ask the forge actor.
    Forge,
    /// This list; the forge actor passes its own.
    Known(Vec<Recipient>),
}

#[cfg(test)]
mod tests {
    use anyhow::anyhow;

    use super::{Outbox, aggregate_delivery_errors};

    #[test]
    fn aggregate_delivery_errors_preserves_every_failure() {
        assert!(aggregate_delivery_errors("repo:r1", Vec::new()).is_ok());

        let single =
            aggregate_delivery_errors("repo:r1", vec![("sub-a".into(), anyhow!("timeout"))])
                .expect_err("single failure");
        let single_msg = format!("{single:#}");
        assert!(single_msg.contains("sub-a"));
        assert!(single_msg.contains("timeout"));

        let multi = aggregate_delivery_errors(
            "repo:r1",
            vec![
                ("sub-a".into(), anyhow!("timeout")),
                ("sub-b".into(), anyhow!("refused")),
            ],
        )
        .expect_err("multiple failures");
        let multi_msg = format!("{multi:#}");
        assert!(multi_msg.contains("sub-a") && multi_msg.contains("timeout"));
        assert!(multi_msg.contains("sub-b") && multi_msg.contains("refused"));
    }

    #[test]
    fn forge_wide_sources_never_reach_an_installation() {
        // The identity actor never belongs to a repository, so no installation on any
        // repository receives its events.
        let identity = Outbox::new("identity".to_owned());
        assert!(!identity.reaches("installation-1", "repo-1", ""));
    }

    #[test]
    fn a_repository_reaches_its_own_installations_only() {
        let repo = Outbox::new("repo:repo-1".to_owned());
        repo.set_repo("repo-1".to_owned());
        assert!(repo.reaches("installation-1", "repo-1", ""));
        assert!(repo.reaches("installation-1", "repo-1", "chat"));
        assert!(!repo.reaches("installation-2", "repo-2", ""));
    }

    #[test]
    fn a_ci_ledger_reaches_its_repositorys_installations() {
        let ledger = Outbox::new("ci_ledger:repo-1".to_owned());
        assert!(!ledger.reaches("installation-1", "repo-1", ""));
        ledger.set_repo("repo-1".to_owned());
        assert!(ledger.reaches("installation-1", "repo-1", ""));
        assert!(ledger.reaches("installation-1", "repo-1", "tartan"));
        assert!(!ledger.reaches("installation-2", "repo-2", ""));
    }

    #[test]
    fn a_ci_ledger_gives_a_project_only_its_own_runs() {
        let ledger = Outbox::new("ci_ledger:repo-1".to_owned());
        let web = serde_json::json!({"run": {"project_name": "web"}});
        let check = serde_json::json!({"project_name": "web"});
        let nameless = serde_json::json!({"attempt_id": "a"});
        assert!(
            ledger.concerns(&web, "api"),
            "unscoped sources reach every project"
        );
        ledger.set_event_project(&["/run/project_name", "/project_name"]);
        assert!(ledger.concerns(&web, "web"));
        assert!(!ledger.concerns(&web, "api"));
        assert!(!ledger.concerns(&check, "api"));
        assert!(
            ledger.concerns(&web, ""),
            "the repository's installations see every run"
        );
        assert!(ledger.concerns(&nameless, "api"));
    }

    #[test]
    fn an_installation_reaches_its_own_project_only() {
        let issues = Outbox::new("extension:issues-chat".to_owned());
        issues.set_repo("repo-1".to_owned());
        issues.set_project("chat".to_owned());
        assert!(issues.reaches("kanban-chat", "repo-1", "chat"));
        assert!(!issues.reaches("kanban-web", "repo-1", "web"));
        assert!(!issues.reaches("kanban-repo", "repo-1", ""));
        assert!(!issues.reaches("issues-chat", "repo-1", "chat"));

        let repository = Outbox::new("extension:issues-repo".to_owned());
        repository.set_repo("repo-1".to_owned());
        assert!(repository.reaches("kanban-repo", "repo-1", ""));
        assert!(!repository.reaches("kanban-chat", "repo-1", "chat"));
    }
}
