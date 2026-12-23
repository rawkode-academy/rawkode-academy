//! Telling subscribers and extensions about an actor's events.
//!
//! A flush asks its log which types of events were recorded since the last one and looks up who
//! registered for those: the repository answers for its extensions, the forge for its
//! subscribers. It notes each of them down (see [`crate::deliveries`]) and tells only them. An
//! event nobody registered for costs nothing per subscriber or extension. A subscriber that is new
//! to a source is noted too, whatever its events are, and receives what the log has for it.
//!
//! An extension is told that there are events for it, with [`Notify`], and fetches them itself
//! with [`PullEvents`]. A subscriber and the people's inbox are sent theirs. Either way a
//! recipient keeps its note until it has answered, so it hears of every event at least once and
//! of each source's in order. One that cannot be told is tried again, less and less often, and
//! holds up nobody else. An alarm wakes the source for as long as there are notes, so they
//! survive its sleep or a crash.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow, bail};
use rivetkit::prelude::*;
use serde::{Deserialize, Serialize};
use tokio::sync::{Mutex, MutexGuard};
use tokio::task::JoinSet;

use crate::actors::forge::ListRecipients;
use crate::actors::subscriber::Deliver;
use crate::clients::{existing_repo_handle, existing_subscriber_handle, extension_handle};
use crate::clock::{RetryBackoff, RetryPolicy, system_now_ms};
use crate::deliveries::{self, Selection, Waiting, Wanted};
use crate::sql::now_ms;
use crate::{
    Notify, PlanRef, PullEvents, Pulled, Recipient, Registration, WhoWants, inbox_handle, plan,
};
use tracing::Instrument as _;

/// The most events sent to a subscriber, or fetched by an extension, in one call.
const BATCH: u32 = 100;
/// How long a source looks for an installation's next events before it answers without any.
const SEARCH: Duration = Duration::from_secs(5);

/// How many recipients are told at once.
const CONCURRENCY: usize = 8;

/// How long a recipient has to answer. The next flush waits for this one, so one that hangs must
/// not hold it up for long; it is tried again, and knows what it already has.
const ANSWER_WITHIN: Duration = Duration::from_secs(60);

/// When a source is woken again after it began to tell its recipients, should it stop before it
/// is done.
const GUARD: Duration = Duration::from_secs(90);

/// How long nothing happens before that alarm goes. Setting and dropping one are both writes, so
/// events that follow each other share it.
const QUIET: Duration = Duration::from_secs(5);

/// How an installation is named in the notes, before its id.
const INSTALLATION: &str = "installation:";

/// Delivers any events not yet delivered. Every event source handles it; the source also
/// schedules it to retry a failed delivery.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Flush {}

impl Action for Flush {
    type Output = ();

    const NAME: &'static str = "flush";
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
    // Where an event's data names the project it concerns (JSON paths, the first present
    // wins), for a source whose
    // events each concern one project, like the CI ledger's runs: an installation on a project
    // then receives only that project's events. Events that name none reach every project.
    event_project: std::sync::Mutex<&'static [&'static str]>,
    // One flush at a time per source, so a subscriber sees each source's events in order.
    flushing: Mutex<()>,
    // A background flush is waiting for its turn, and will deliver what is recorded meanwhile.
    waiting: AtomicBool,
    // Whether there may be notes: known only once this actor has read them.
    noted: AtomicBool,
    // The delay after a flush that could not look anything up.
    backoff: std::sync::Mutex<RetryBackoff>,
    // How many flushes began.
    flushes: AtomicU64,
    // How long until the alarm that is set before recipients are told.
    guard: Duration,
    // The scheduled flush this actor knows of, and when it is due.
    alarm: Mutex<Option<(String, i64)>>,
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
            noted: AtomicBool::new(true),
            backoff: std::sync::Mutex::new(RetryBackoff::new(RetryPolicy::notify())),
            flushes: AtomicU64::new(0),
            guard: GUARD,
            alarm: Mutex::new(None),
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

    /// Records where each event's data names the project it concerns: JSON paths such as
    /// `$.run.project_name`, the first present wins. The log needs
    /// [`crate::event_log::index`] with the same paths.
    pub(crate) fn set_event_project(&self, paths: &'static [&'static str]) {
        *self
            .event_project
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = paths;
    }

    fn event_project(&self) -> &'static [&'static str] {
        *self
            .event_project
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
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

    /// The project of the extension this source is; `None` when it is not one.
    fn extension_project(&self) -> Option<String> {
        self.source
            .starts_with("extension:")
            .then(|| self.project())
    }

    /// Whether an installation on `project` (`""`: the repository's own) may receive events of this
    /// source. The repository's and its CI ledger's reach every project, an extension's the others
    /// on its own project. An extension never receives its own, so one that emits what it
    /// registered for cannot feed itself.
    fn reaches(&self, installation_id: &str, project: &str) -> bool {
        self.source
            .strip_prefix("extension:")
            .is_none_or(|own| own != installation_id && self.project() == project)
    }

    /// The events of this source that go to an installation, for [`PullEvents`].
    pub(crate) async fn pull<A: Actor>(&self, ctx: &Ctx<A>, pull: PullEvents) -> Result<Pulled> {
        let Some(through) = pull.through else {
            return Ok(Pulled {
                events: Vec::new(),
                scanned: deliveries::end(ctx.sql()).await?,
            });
        };
        if pull.after >= through || !self.reaches(&pull.installation_id, &pull.project) {
            return Ok(Pulled {
                events: Vec::new(),
                scanned: through.max(pull.after),
            });
        }
        let mut selection = Selection {
            registrations: &pull.registrations,
            project: &pull.project,
            project_paths: self.event_project(),
            after: pull.after,
            through,
        };
        // Its events may be far apart, and it writes down its place for every answer.
        let started = Instant::now();
        let (mut events, scanned) = loop {
            let (events, scanned) =
                deliveries::select(ctx.sql(), &self.source, selection, BATCH).await?;
            if !events.is_empty() || scanned >= through || started.elapsed() > SEARCH {
                break (events, scanned);
            }
            selection.after = scanned;
        };
        events.retain(|event| plan::wants(&pull.registrations, &pull.installation_id, event));
        Ok(Pulled { events, scanned })
    }

    fn source_kind(&self) -> &str {
        self.source
            .split_once(':')
            .map_or(self.source.as_str(), |(prefix, _)| prefix)
    }

    /// Flushes in the background, and schedules another flush for what could not be told.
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
                // `wait_until` alone lets an idle actor sleep in the middle of it.
                let flush = ctx.keep_awake(outbox.flush_locked(&ctx, subscribers, flushing));
                if let Err(error) = flush.await {
                    tracing::warn!(source = %outbox.source, %error, "could not look up who registered for events");
                }
            }
            .instrument(parent_span),
        );
    }

    /// Looks up who registered for the events recorded since the last flush, and tells everyone who
    /// is waiting. Fails when it could not look them up; a recipient that cannot be told is tried
    /// again later.
    #[tracing::instrument(skip(self, ctx, subscribers), fields(source = %self.source))]
    pub(crate) async fn flush<A: Actor>(
        self: &Arc<Self>,
        ctx: &Ctx<A>,
        mut subscribers: SubscriberSource,
    ) -> Result<()> {
        let flushing = self.flushing.lock().await;
        // Asked for by name: there may be a new subscriber, though nothing was recorded.
        if let Err(error) = subscribers.list(ctx).await {
            tracing::debug!(source = %self.source, %error, "could not list subscribers");
        }
        self.flush_locked(ctx, subscribers, flushing).await
    }

    async fn flush_locked<A: Actor>(
        self: &Arc<Self>,
        ctx: &Ctx<A>,
        mut subscribers: SubscriberSource,
        _flushing: MutexGuard<'_, ()>,
    ) -> Result<()> {
        self.flushes.fetch_add(1, Ordering::AcqRel);
        let looked_up = self.look_up(ctx, &mut subscribers).await;
        // Those already waiting are told even when nobody new could be looked up.
        let told = self.tell_waiting(ctx, &mut subscribers).await;
        let result = looked_up.and(told);
        let next = match &result {
            Ok(next) => {
                self.backoff
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .record_success();
                *next
            }
            Err(_) => {
                let delay = self
                    .backoff
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .record_failure();
                tartan_telemetry::metrics().record_outbox_retry(self.source_kind());
                Some(delay.unwrap_or(GUARD))
            }
        };
        match next {
            Some(_) => self.set_alarm(ctx, next).await,
            None => self.drop_alarm_later(ctx).await,
        }
        result.map(|_| ())
    }

    /// Notes down who registered for the events recorded since the last lookup.
    async fn look_up<A: Actor>(
        &self,
        ctx: &Ctx<A>,
        subscribers: &mut SubscriberSource,
    ) -> Result<()> {
        while self.look_up_next(ctx, subscribers).await? {}
        Ok(())
    }

    /// Notes down who registered for the first of those events. Whether there may be more.
    async fn look_up_next<A: Actor>(
        &self,
        ctx: &Ctx<A>,
        subscribers: &mut SubscriberSource,
    ) -> Result<bool> {
        let pending = deliveries::pending(ctx.sql(), !self.event_project().is_empty()).await?;
        if pending.is_empty() && matches!(subscribers, SubscriberSource::Forge) {
            return Ok(false);
        }
        let more = pending.more;
        let (mut registered, mut others) = (Vec::new(), Vec::new());
        for recipient in subscribers.list(ctx).await? {
            let wants = match recipient {
                Recipient::Store { subscriber } => {
                    pending.everyone
                        || pending
                            .kinds
                            .iter()
                            .any(|kind| subscriber.pattern.matches(&kind.kind))
                }
                Recipient::Inbox => !pending.is_empty(),
            };
            if wants {
                registered.push(recipient.delivery_key());
            } else {
                others.push(recipient.delivery_key());
            }
        }
        let (new, routed) = deliveries::newcomers(ctx.sql(), &others).await?;
        let through = pending.through.max(routed);
        if pending.is_empty() && (new.is_empty() || through == 0) {
            return Ok(false);
        }
        registered.extend(new);
        let mut wanted: Vec<_> = registered
            .into_iter()
            .map(|recipient| Wanted {
                recipient,
                pool: None,
                revision: 0,
            })
            .collect();
        if let Some(repo_id) = self.repo()
            && !pending.is_empty()
        {
            let installations = existing_repo_handle(&ctx.client()?, &repo_id)?
                .send(WhoWants {
                    source: self.source.clone(),
                    project: self.extension_project(),
                    kinds: pending.kinds,
                    everyone: pending.everyone,
                })
                .await?;
            wanted.extend(installations.into_iter().map(|installation| Wanted {
                recipient: format!("{INSTALLATION}{}", installation.installation_id),
                pool: installation.pool,
                revision: installation.plan.revision,
            }));
        }
        if !wanted.is_empty() {
            // Before the notes exist, so that nothing can stop this actor for good in between.
            self.set_alarm(ctx, Some(self.guard)).await;
            self.noted.store(true, Ordering::Release);
        }
        deliveries::note(ctx.sql(), wanted, through).await?;
        Ok(more)
    }

    /// Tells everyone whose time has come, and returns how long the next one still waits.
    async fn tell_waiting<A: Actor>(
        self: &Arc<Self>,
        ctx: &Ctx<A>,
        subscribers: &mut SubscriberSource,
    ) -> Result<Option<Duration>> {
        if !self.noted.load(Ordering::Acquire) {
            return Ok(None);
        }
        let now = now_ms();
        let (due, later): (Vec<_>, Vec<_>) = deliveries::waiting(ctx.sql())
            .await?
            .into_iter()
            .partition(|waiting| waiting.next_at <= now);
        if !due.is_empty() {
            self.set_alarm(ctx, Some(self.guard)).await;
        }
        let mut next_at = later.iter().map(|waiting| waiting.next_at).min();
        let mut due = due.into_iter();
        let mut tasks = JoinSet::new();
        let (mut told, mut delayed) = (Vec::new(), Vec::new());
        loop {
            while tasks.len() < CONCURRENCY
                && let Some(waiting) = due.next()
            {
                let recipient = if waiting.recipient.starts_with(INSTALLATION) {
                    None
                } else {
                    let list = subscribers.list(ctx).await?;
                    let found = list.iter().find(|r| r.delivery_key() == waiting.recipient);
                    if found.is_none() {
                        // It was removed.
                        told.push((waiting.recipient, waiting.through));
                        continue;
                    }
                    found.cloned()
                };
                let (outbox, ctx) = (Arc::clone(self), ctx.clone());
                tasks.spawn(async move {
                    let outcome = outbox.tell(&ctx, recipient.as_ref(), &waiting).await;
                    (waiting, outcome)
                });
            }
            let joined = tasks.join_next().await;
            let finished = joined.is_none();
            match joined {
                Some(Ok((waiting, Ok(())))) => {
                    // What a subscriber was delivered is recorded already.
                    if waiting.recipient.starts_with(INSTALLATION) {
                        told.push((waiting.recipient, waiting.through));
                    }
                }
                Some(Ok((waiting, Err(error)))) => {
                    let attempts = waiting.attempts.saturating_add(1);
                    tracing::warn!(source = %self.source, recipient = %waiting.recipient,
                        attempts, %error, "could not tell a recipient about events");
                    tartan_telemetry::metrics().record_outbox_retry(self.source_kind());
                    let delay = RetryPolicy::notify()
                        .delay_for_failure(attempts)
                        .unwrap_or(GUARD);
                    let at = now_ms().saturating_add(i64::try_from(delay.as_millis())?);
                    next_at = Some(next_at.map_or(at, |next| next.min(at)));
                    delayed.push((waiting.recipient, at));
                }
                // Its note stays as it is: it is due at once.
                Some(Err(error)) => {
                    tracing::error!(source = %self.source, %error, "telling a recipient panicked");
                    next_at = Some(now_ms().saturating_add(5_000));
                }
                None => {}
            }
            // A few at a time, so a flush that is cut off repeats little.
            if finished || told.len() + delayed.len() >= CONCURRENCY {
                deliveries::told(ctx.sql(), &std::mem::take(&mut told)).await?;
                deliveries::delay(ctx.sql(), &std::mem::take(&mut delayed)).await?;
            }
            if finished {
                break;
            }
        }
        let Some(next_at) = next_at else {
            self.noted.store(false, Ordering::Release);
            return Ok(None);
        };
        let delay = next_at.saturating_sub(now_ms()).max(0);
        Ok(Some(Duration::from_millis(u64::try_from(delay)?)))
    }

    /// Tells one recipient about the events up to `waiting.through`: `recipient`, or an
    /// installation when there is none.
    async fn tell<A: Actor>(
        &self,
        ctx: &Ctx<A>,
        recipient: Option<&Recipient>,
        waiting: &Waiting,
    ) -> Result<()> {
        if let Some(recipient) = recipient {
            return self.deliver(ctx, recipient, waiting).await;
        }
        let installation_id = waiting
            .recipient
            .strip_prefix(INSTALLATION)
            .ok_or_else(|| anyhow!("{} is not an installation", waiting.recipient))?;
        let notify = Notify {
            source: self.source.clone(),
            through: waiting.through,
            plan: PlanRef {
                repo_id: self
                    .repo()
                    .ok_or_else(|| anyhow!("the source's repository is not known"))?,
                revision: waiting.revision,
            },
            delivered: waiting.delivered,
        };
        let extension = extension_handle(&ctx.client()?, installation_id, waiting.pool.clone())?;
        answered(extension.send(notify))
            .instrument(tracing::info_span!("outbox.notify", source = %self.source))
            .await
    }

    /// Sends a subscriber or the people's inbox the events it registered for, page by page.
    async fn deliver<A: Actor>(
        &self,
        ctx: &Ctx<A>,
        recipient: &Recipient,
        waiting: &Waiting,
    ) -> Result<()> {
        let pattern = match recipient {
            Recipient::Store { subscriber } => subscriber.pattern.clone(),
            _ => ">".parse()?,
        };
        let registrations = [Registration {
            event: pattern,
            history: true,
            listed_at: 0,
        }];
        // What it has, and how far the log was read for it.
        let (mut delivered, mut after) = (waiting.delivered, waiting.delivered);
        while after < waiting.through {
            let selection = Selection {
                registrations: &registrations,
                project: "",
                project_paths: self.event_project(),
                after,
                through: waiting.through,
            };
            let (mut events, scanned) =
                deliveries::select(ctx.sql(), &self.source, selection, BATCH).await?;
            events.retain(|event| registrations.iter().any(|r| r.event.matches(&event.kind)));
            let sending = !events.is_empty();
            if sending {
                let batch = Deliver {
                    source: self.source.clone(),
                    after: delivered,
                    through: scanned,
                    events,
                };
                self.send(ctx, recipient, batch).await?;
            }
            if sending || scanned >= waiting.through {
                delivered = scanned;
                deliveries::advance(ctx.sql(), &[(waiting.recipient.clone(), scanned)]).await?;
            }
            after = scanned;
        }
        Ok(())
    }

    async fn send<A: Actor>(
        &self,
        ctx: &Ctx<A>,
        recipient: &Recipient,
        batch: Deliver,
    ) -> Result<()> {
        let recipient_kind = match recipient {
            Recipient::Store { .. } => "subscriber",
            _ => "inbox",
        };
        let delivery_span = tracing::info_span!(
            "outbox.deliver",
            source = %self.source,
            recipient_kind,
            count = batch.events.len(),
        );
        if tartan_telemetry::current_traceparent().is_none()
            && let Some(event) = batch.events.iter().rev().find(|e| e.traceparent.is_some())
        {
            tartan_telemetry::set_parent_from_traceparent(
                &delivery_span,
                event.traceparent.as_deref(),
                event.tracestate.as_deref(),
            );
        }
        let oldest_at_ms = batch.events.first().map(|e| e.at_ms);
        let client = ctx.client()?;
        async {
            match recipient {
                Recipient::Store { subscriber } => {
                    let store = existing_subscriber_handle(&client, subscriber.name.as_str())?;
                    answered(store.send(batch)).await
                }
                _ => answered(inbox_handle(&client)?.send(batch)).await,
            }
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
        Ok(())
    }

    /// Has this actor flush again in `delay`, or not at all, in place of what was scheduled before.
    /// The new alarm exists before the old one goes.
    async fn set_alarm<A: Actor>(&self, ctx: &Ctx<A>, delay: Option<Duration>) {
        let mut alarm = self.alarm.lock().await;
        let now = system_now_ms();
        let at = delay
            .map(|delay| now.saturating_add(i64::try_from(delay.as_millis()).unwrap_or(i64::MAX)));
        // One that is due within the guard's time anyway serves as well.
        if let (Some((_, due)), Some(at)) = (alarm.as_ref(), at)
            && (now..=at).contains(due)
        {
            return;
        }
        let new = match at {
            None => None,
            Some(at) => match self.schedule(ctx, at).await {
                Ok(id) => Some((id, at)),
                Err(error) => {
                    tracing::error!(source = %self.source, %error, "could not schedule a flush");
                    return;
                }
            },
        };
        if let Some((old, _)) = std::mem::replace(&mut *alarm, new)
            && let Err(error) = ctx.schedule().cancel(&old).await
        {
            // It fires, and finds nothing to do.
            tracing::debug!(source = %self.source, %error, "could not cancel a flush");
        }
    }

    /// Drops the alarm unless another flush begins soon.
    async fn drop_alarm_later<A: Actor>(self: &Arc<Self>, ctx: &Ctx<A>) {
        if self.alarm.lock().await.is_none() {
            return;
        }
        let flushes = self.flushes.load(Ordering::Acquire);
        let (outbox, ctx) = (Arc::clone(self), ctx.clone());
        ctx.clone().wait_until(async move {
            tokio::time::sleep(QUIET).await;
            let _flushing = outbox.flushing.lock().await;
            if outbox.flushes.load(Ordering::Acquire) == flushes {
                outbox.set_alarm(&ctx, None).await;
            }
        });
    }

    async fn schedule<A: Actor>(&self, ctx: &Ctx<A>, at_ms: i64) -> Result<String> {
        let args = rivetkit::action::encode_positional(&Flush {})?;
        ctx.schedule().at(at_ms, Flush::NAME, &args).await
    }
}

/// The answer of a recipient, or an error once it took too long.
async fn answered(call: impl Future<Output = Result<()>>) -> Result<()> {
    match tokio::time::timeout(ANSWER_WITHIN, call).await {
        Ok(answer) => answer,
        Err(_) => bail!("no answer within {} seconds", ANSWER_WITHIN.as_secs()),
    }
}

/// Where a flush finds the people's inbox and the subscribers.
#[derive(Clone, Debug)]
pub(crate) enum SubscriberSource {
    /// Ask the forge actor.
    Forge,
    /// This list; the forge actor passes its own.
    Known(Vec<Recipient>),
}

impl SubscriberSource {
    /// The list, asked for at most once.
    async fn list<A: Actor>(&mut self, ctx: &Ctx<A>) -> Result<&[Recipient]> {
        if matches!(self, Self::Forge) {
            let recipients = crate::forge_handle(&ctx.client()?)?
                .send(ListRecipients {})
                .await?;
            *self = Self::Known(recipients);
        }
        match self {
            Self::Known(list) => Ok(list),
            Self::Forge => bail!("the forge's subscribers were not read"),
        }
    }
}

#[cfg(test)]
mod engine_tests;

#[cfg(test)]
mod tests {
    use super::Outbox;

    #[test]
    fn a_repositorys_events_reach_every_project() {
        for source in ["repo:repo-1", "ci_ledger:repo-1"] {
            let source = Outbox::new(source.to_owned());
            assert!(source.reaches("installation-1", ""));
            assert!(source.reaches("installation-1", "chat"));
            assert_eq!(source.extension_project(), None);
        }
    }

    #[test]
    fn an_extensions_events_stay_on_its_project() {
        let issues = Outbox::new("extension:issues-chat".to_owned());
        issues.set_project("chat".to_owned());
        assert_eq!(issues.extension_project().as_deref(), Some("chat"));
        assert!(issues.reaches("kanban-chat", "chat"));
        assert!(!issues.reaches("kanban-web", "web"));
        assert!(!issues.reaches("kanban-repo", ""));
        assert!(!issues.reaches("issues-chat", "chat"), "never its own");

        let repository = Outbox::new("extension:issues-repo".to_owned());
        assert!(repository.reaches("kanban-repo", ""));
        assert!(!repository.reaches("kanban-chat", "chat"));
    }
}
