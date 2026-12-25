//! The installation's inbox: the events it registered for, from every source, each until
//! `on-event` has handled it.
//!
//! A source tells it with [`Notify`] how far its log goes. That is stored, with an alarm, before
//! the answer. The installation then fetches the events after its own place in that log, stores
//! each page with its new place in one transaction, and handles them one at a time, in the
//! source's order. Handling an event and deleting it from the inbox commit together. So a crash
//! at any point repeats nothing and loses nothing: whatever is left undone is in these tables.

use super::*;
use crate::clock::RetryPolicy;
use crate::faults::reach;
use crate::plan::{Notify, PullEvents, Pulled, Registration, wants};
use crate::sql::{insert_json, now_ms, optional_integer, optional_text};

/// `_tartan_cursors` holds the installation's place in each source, and how far the source said
/// its log goes (`through`; NULL: not known yet, ask).
pub(super) const INBOX_SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS _tartan_inbox (
        source TEXT NOT NULL,
        seq INTEGER NOT NULL,
        type TEXT NOT NULL,
        body TEXT NOT NULL,
        attempts INTEGER NOT NULL DEFAULT 0,
        next_at INTEGER NOT NULL DEFAULT 0,
        failing_since INTEGER,
        PRIMARY KEY (source, seq)
    )
";

/// How long the actor may be gone before an alarm wakes it to go on with what is undone.
const ALARM_MS: i64 = 60 * 1000;

/// How long nothing happens before that alarm goes.
const QUIET: Duration = Duration::from_secs(5);

/// The longest an installation waits before it fetches what it was told of. Those told of the
/// same event then do not all read from its source at once.
const SPREAD_MS: u64 = 150;

/// How many events are read from the inbox at once.
const READ: i64 = 20;

/// An event the extension keeps putting off becomes a dead letter after this long.
const GIVE_UP_MS: i64 = 24 * 60 * 60 * 1000;

/// Delays between attempts at a source, or at an event that the extension put off.
const RETRY: RetryPolicy = RetryPolicy::notify();

/// Goes on with the inbox. The actor schedules it for as long as something in it is undone.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct RunInbox {}

impl Action for RunInbox {
    type Output = ();

    const NAME: &'static str = "runInbox";
}

/// The state of the inbox that need not survive the actor.
#[derive(Debug, Default)]
pub(super) struct InboxState {
    // One run at a time.
    running: tokio::sync::Mutex<()>,
    // A run is waiting for its turn, and will find what is stored meanwhile.
    waiting: AtomicBool,
    // The newest plan a source found the installation in.
    told: AtomicI64,
    // Whether the plan was asked for since the actor started.
    asked: AtomicBool,
    // The alarm that is set, and when it is due.
    alarm: tokio::sync::Mutex<Option<(String, i64)>>,
    // How often it was told, or ran.
    runs: AtomicU64,
}

/// A source with events to fetch.
struct Behind {
    source: String,
    seq: u64,
    through: Option<u64>,
    attempts: u32,
}

/// An event in the inbox.
struct Waiting {
    envelope: Envelope,
    attempts: u32,
    failing_since: Option<i64>,
}

enum EventOutcome {
    Succeeded {
        staged: CommitEffectsOutcome,
        batches: Option<Vec<closing::Batch>>,
    },
    Retry(RetryReason),
    DeadLetter(String),
}

#[derive(Debug, thiserror::Error)]
enum RetryReason {
    #[error("unavailable: {0}")]
    Unavailable(String),
    #[error("host could not deliver effects: {0}")]
    Host(#[source] anyhow::Error),
}

#[derive(Debug, PartialEq, Eq)]
enum RetryPlan {
    RetryHost,
    RetryGuest { since: i64 },
    DeadLetter(String),
}

impl RetryReason {
    /// The one-day limit applies to consecutive guest refusals. Staging
    /// follows a successful guest call, so it ends that interval.
    fn plan(&self, previous: Option<i64>, now: i64) -> RetryPlan {
        match self {
            Self::Host(_) => RetryPlan::RetryHost,
            Self::Unavailable(_) => {
                let since = previous.unwrap_or(now);
                if now.saturating_sub(since) >= GIVE_UP_MS {
                    return RetryPlan::DeadLetter(self.to_string());
                }
                RetryPlan::RetryGuest { since }
            }
        }
    }
}

impl From<StageError> for EventOutcome {
    fn from(error: StageError) -> Self {
        match error {
            StageError::Rejected(reason) => Self::DeadLetter(format!("{reason:#}")),
            StageError::Host(source) => Self::Retry(RetryReason::Host(source)),
        }
    }
}

impl Handler<Notify> for Extension {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: Notify) -> Result<()> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "extension", Notify::NAME, async move {
            // An installation never receives its own events, so an extension that emits what it
            // registered for cannot feed itself.
            if action.source == self.outbox_source() {
                return Ok(());
            }
            // Keeps an alarm that is about to be dropped.
            self.inbox.runs.fetch_add(1, Ordering::AcqRel);
            self.set_alarm(&ctx).await?;
            ctx.sql()
                .execute(
                    "INSERT INTO _tartan_cursors (source, seq, through, repo_id)
                     VALUES (?, ?, ?, ?)
                     ON CONFLICT (source) DO UPDATE SET seq = MAX(seq, excluded.seq),
                       through = MAX(through, excluded.through), repo_id = excluded.repo_id,
                       next_at = 0",
                    Some(vec![
                        param_text(action.source.as_str()),
                        param_integer(i64::try_from(action.delivered)?),
                        param_integer(i64::try_from(action.through)?),
                        param_text(action.plan.repo_id.as_str()),
                    ]),
                )
                .await?;
            self.inbox
                .told
                .fetch_max(action.plan.revision, Ordering::AcqRel);
            self.run_inbox_later(&ctx);
            Ok(())
        })
        .await
    }
}

impl Handler<RunInbox> for Extension {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, _action: RunInbox) -> Result<()> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "extension", RunInbox::NAME, async move {
            // The alarm that called is used up.
            self.inbox.alarm.lock().await.take();
            self.set_alarm(&ctx).await?;
            self.run_inbox_later(&ctx);
            Ok(())
        })
        .await
    }
}

/// Whether the inbox, or a source, has anything left to do.
pub(super) async fn undone(ctx: &Ctx<Extension>) -> Result<bool> {
    let result = ctx
        .sql()
        .query(
            "SELECT EXISTS (SELECT 1 FROM _tartan_inbox)
                 OR EXISTS (SELECT 1 FROM _tartan_cursors WHERE through IS NULL OR through > seq)",
            None,
        )
        .await?;
    match result.rows.first() {
        Some(row) => Ok(crate::sql::integer(row, 0)? != 0),
        None => Ok(false),
    }
}

/// The statements that make an installation which is new, or back, fetch the history of
/// `sources`, and give events that waited since it was removed another day.
pub(super) async fn start_over(
    tx: &SqliteTransaction,
    sources: &[String],
    repo_id: &str,
) -> Result<()> {
    if !sources.is_empty() {
        tx.execute(
            "INSERT INTO _tartan_cursors (source, seq, through, repo_id)
             SELECT value, 0, NULL, ?1 FROM json_each(?2) WHERE true
             ON CONFLICT (source) DO UPDATE SET through = NULL, repo_id = ?1, next_at = 0",
            Some(vec![
                param_text(repo_id),
                param_text(json!(sources).to_string()),
            ]),
        )
        .await?;
    }
    tx.execute(
        "UPDATE _tartan_inbox SET attempts = 0, next_at = 0, failing_since = NULL",
        None,
    )
    .await?;
    Ok(())
}

impl Extension {
    /// Makes sure the actor is woken within [`ALARM`], by an alarm that outlives it.
    async fn set_alarm(&self, ctx: &Ctx<Self>) -> Result<()> {
        let mut alarm = self.inbox.alarm.lock().await;
        let now = now_ms();
        // Events that follow each other share one, as setting it is a write.
        if alarm
            .as_ref()
            .is_some_and(|(_, due)| *due > now + ALARM_MS / 2)
        {
            return Ok(());
        }
        self.replace_alarm(ctx, &mut alarm, now + ALARM_MS).await
    }

    /// Has the actor woken at `at` to go on, whatever was set before.
    pub(super) async fn wake_at(&self, ctx: &Ctx<Self>, at: i64) -> Result<()> {
        let mut alarm = self.inbox.alarm.lock().await;
        self.replace_alarm(ctx, &mut alarm, at).await
    }

    async fn replace_alarm(
        &self,
        ctx: &Ctx<Self>,
        alarm: &mut Option<(String, i64)>,
        at: i64,
    ) -> Result<()> {
        let args = rivetkit::action::encode_positional(&RunInbox {})?;
        let next = ctx.schedule().at(at, RunInbox::NAME, &args).await?;
        if let Some((event_id, _)) = alarm.replace((next, at)) {
            ctx.schedule().cancel(&event_id).await?;
        }
        Ok(())
    }

    /// Drops the alarm unless something else arrives soon.
    fn drop_alarm_later(self: &Arc<Self>, ctx: &Ctx<Self>) {
        let runs = self.inbox.runs.load(Ordering::Acquire);
        let (this, ctx) = (Arc::clone(self), ctx.clone());
        ctx.clone().wait_until(async move {
            tokio::time::sleep(QUIET).await;
            let _running = this.inbox.running.lock().await;
            let mut alarm = this.inbox.alarm.lock().await;
            if this.inbox.runs.load(Ordering::Acquire) == runs
                && !this.inbox.waiting.load(Ordering::Acquire)
                && let Some((event_id, _)) = alarm.take()
                && let Err(error) = ctx.schedule().cancel(&event_id).await
            {
                // It fires, and finds nothing to do.
                tracing::debug!(installation = %this.id, %error, "could not cancel an alarm");
            }
        });
    }

    /// Runs the inbox in the background, keeping the actor awake until it is done.
    pub(super) fn run_inbox_later(self: &Arc<Self>, ctx: &Ctx<Self>) {
        if self.inbox.waiting.swap(true, Ordering::AcqRel) {
            return;
        }
        let (this, ctx) = (Arc::clone(self), ctx.clone());
        ctx.clone().wait_until(async move {
            let running = this.inbox.running.lock().await;
            let run = ctx.keep_awake(this.run_inbox(&ctx));
            if let Err(error) = run.await {
                // The alarm is still set.
                tracing::warn!(installation = %this.id, error = %format!("{error:#}"),
                    "the inbox stopped; it goes on later");
            }
            drop(running);
        });
    }

    async fn run_inbox(self: &Arc<Self>, ctx: &Ctx<Self>) -> Result<()> {
        self.inbox.runs.fetch_add(1, Ordering::AcqRel);
        reach(ctx, &self.id, "told")?;
        tokio::time::sleep(spread()).await;
        loop {
            // What is stored from here on is for this turn, or for a run that starts after it.
            self.inbox.waiting.store(false, Ordering::Release);
            self.set_alarm(ctx).await?;
            if !self.keep_up_with_sources(ctx).await? {
                // Not installed: what waits stays, and nothing happens until it is again.
                self.drop_alarm_later(ctx);
                return Ok(());
            }
            reach(ctx, &self.id, "planned")?;
            let fetched = self.fetch(ctx).await?;
            reach(ctx, &self.id, "stored")?;
            let handled = self.handle_waiting(ctx).await?;
            if fetched || handled || self.inbox.waiting.load(Ordering::Acquire) {
                continue;
            }
            let next_at = next_attempt(ctx).await?;
            if next_at.is_some_and(|at| at <= now_ms()) {
                continue;
            }
            match next_at {
                Some(next_at) => self.wake_at(ctx, next_at).await?,
                None => self.drop_alarm_later(ctx),
            }
            // Something may have been stored, and its alarm moved, just before that.
            if self.inbox.waiting.load(Ordering::Acquire) {
                continue;
            }
            return Ok(());
        }
    }

    /// Applies the repository's plan when a source found the installation in a newer one, or when
    /// the actor just started. Returns whether it is installed.
    async fn keep_up_with_sources(&self, ctx: &Ctx<Self>) -> Result<bool> {
        let told = self.inbox.told.load(Ordering::Acquire);
        let seen = self.seen.load(Ordering::Acquire);
        if seen != NEVER && seen >= told && self.inbox.asked.load(Ordering::Acquire) {
            return Ok(true);
        }
        let known = ctx
            .sql()
            .query(
                "SELECT repo_id FROM _tartan_cursors WHERE repo_id IS NOT NULL
                 UNION ALL SELECT repo_id FROM _tartan_installation LIMIT 1",
                None,
            )
            .await?;
        let Some(row) = known.rows.first() else {
            return Ok(false);
        };
        let repo_id = text(row, 0)?;
        let _call = self.write_calls("init").await;
        let installed = self.apply_plan(ctx, &repo_id).await?;
        self.inbox.asked.store(true, Ordering::Release);
        Ok(installed)
    }

    /// Fetches the events of every source that has more than the installation has seen. Returns
    /// whether it fetched any.
    async fn fetch(&self, ctx: &Ctx<Self>) -> Result<bool> {
        let behind = ctx
            .sql()
            .query(
                "SELECT source, seq, through, attempts FROM _tartan_cursors
                 WHERE (through IS NULL OR through > seq) AND next_at <= ?",
                Some(vec![param_integer(now_ms())]),
            )
            .await?;
        if behind.rows.is_empty() {
            return Ok(false);
        }
        let Some((spec, registrations)) = self.registered(ctx).await? else {
            return Ok(false);
        };
        let mut fetched = false;
        for row in &behind.rows {
            let source = Behind {
                source: text(row, 0)?,
                seq: u64::try_from(crate::sql::integer(row, 1)?)?,
                through: optional_integer(row, 2)?.map(u64::try_from).transpose()?,
                attempts: u32::try_from(crate::sql::integer(row, 3)?)?,
            };
            match self.fetch_from(ctx, &spec, &registrations, &source).await {
                Ok(()) => fetched = true,
                // One source that does not answer holds up no other.
                Err(error) => {
                    let attempts = source.attempts.saturating_add(1);
                    tracing::warn!(installation = %self.id, source = %source.source, attempts,
                        error = %format!("{error:#}"), "could not fetch events; trying again later");
                    ctx.sql()
                        .execute(
                            "UPDATE _tartan_cursors SET attempts = ?, next_at = ? WHERE source = ?",
                            Some(vec![
                                param_integer(i64::from(attempts)),
                                param_integer(retry_at(attempts)),
                                param_text(source.source),
                            ]),
                        )
                        .await?;
                }
            }
        }
        Ok(fetched)
    }

    /// What the installation runs and what it registered for.
    async fn registered(
        &self,
        ctx: &Ctx<Self>,
    ) -> Result<Option<(InstallationSpec, Vec<Registration>)>> {
        let Some(spec) = self.spec(ctx).await? else {
            return Ok(None);
        };
        let result = ctx
            .sql()
            .query("SELECT registrations FROM _tartan_installation", None)
            .await?;
        let registrations = match result.rows.first() {
            Some(row) => optional_text(row, 0)?
                .map(|json| serde_json::from_str(&json))
                .transpose()?,
            None => None,
        };
        Ok(registrations.map(|registrations| (spec, registrations)))
    }

    /// Fetches the events of one source and stores them with the installation's new place in it.
    async fn fetch_from(
        &self,
        ctx: &Ctx<Self>,
        spec: &InstallationSpec,
        registrations: &[Registration],
        behind: &Behind,
    ) -> Result<()> {
        let client = ctx.client()?;
        let mut pull = PullEvents {
            installation_id: self.id.clone(),
            project: spec
                .project
                .as_ref()
                .map_or_else(String::new, |project| project.name.clone()),
            registrations: registrations.to_vec(),
            after: behind.seq,
            through: behind.through,
        };
        if pull.through.is_none() {
            pull.through = Some(
                pull_from(&client, &behind.source, pull.clone())
                    .await?
                    .scanned,
            );
        }
        let through = pull.through.unwrap_or_default();
        loop {
            let page = if through > pull.after {
                pull_from(&client, &behind.source, pull.clone()).await?
            } else {
                Pulled {
                    scanned: pull.after,
                    ..Pulled::default()
                }
            };
            if page.scanned < through && page.scanned <= pull.after {
                bail!("{} returned nothing after {}", behind.source, pull.after);
            }
            reach(ctx, &self.id, "fetched")?;
            self.store_page(ctx, &behind.source, through, &page).await?;
            pull.after = page.scanned;
            if pull.after >= through {
                return Ok(());
            }
        }
    }

    async fn store_page(
        &self,
        ctx: &Ctx<Self>,
        source: &str,
        through: u64,
        page: &Pulled,
    ) -> Result<()> {
        let rows = page
            .events
            .iter()
            .map(|event| {
                Ok(json!({
                    "seq": event.seq, "type": event.kind, "body": serde_json::to_string(event)?,
                }))
            })
            .collect::<Result<Vec<_>>>()?;
        let place = vec![
            param_text(source),
            param_integer(i64::try_from(page.scanned)?),
            param_integer(i64::try_from(through)?),
        ];
        let source = source.to_owned();
        crate::sql::run_tx(ctx.sql(), "inbox_store", move |tx| async move {
            let insert = format!(
                "INSERT OR IGNORE INTO _tartan_inbox (source, seq, type, body)
                 SELECT '{}', value ->> 'seq', value ->> 'type', value ->> 'body'
                 FROM json_each(?)",
                source.replace('\'', "''"),
            );
            insert_json(&tx, &insert, rows).await?;
            tx.execute(
                "UPDATE _tartan_cursors SET seq = MAX(seq, ?2), through = MAX(COALESCE(through, 0), ?3),
                   attempts = 0, next_at = 0
                 WHERE source = ?1",
                Some(place),
            )
            .await?;
            Ok(())
        })
        .await
    }

    /// Hands the extension the events that wait, each source's in order. Returns whether there
    /// were any.
    async fn handle_waiting(&self, ctx: &Ctx<Self>) -> Result<bool> {
        // A source whose oldest event the extension put off waits; the others go on.
        let result = ctx
            .sql()
            .query(
                "SELECT body, attempts, failing_since FROM _tartan_inbox AS event
                 WHERE NOT EXISTS (SELECT 1 FROM _tartan_inbox AS other
                                   WHERE other.source = event.source AND other.next_at > ?)
                 ORDER BY source, seq LIMIT ?",
                Some(vec![param_integer(now_ms()), param_integer(READ)]),
            )
            .await?;
        let mut put_off = BTreeSet::new();
        for row in &result.rows {
            let waiting = Waiting {
                envelope: serde_json::from_str(&text(row, 0)?)?,
                attempts: u32::try_from(crate::sql::integer(row, 1)?)?,
                failing_since: optional_integer(row, 2)?,
            };
            let source = waiting.envelope.source.clone();
            if put_off.contains(&source) {
                continue;
            }
            // New settings apply from the next event on.
            if !self.keep_up_with_sources(ctx).await? {
                return Ok(true);
            }
            if !self.handle_event(ctx, waiting).await? {
                put_off.insert(source);
            }
            tokio::task::yield_now().await;
        }
        Ok(!result.rows.is_empty())
    }

    /// Hands the extension one event, holding the write lock only for that, so other calls get
    /// their turn in between. Returns whether the event is done with.
    async fn handle_event(&self, ctx: &Ctx<Self>, waiting: Waiting) -> Result<bool> {
        let _call = self.write_calls("on-event").await;
        let envelope = &waiting.envelope;
        let (_, loaded) = self.installed(ctx).await?;
        let Some((spec, registrations)) = self.registered(ctx).await? else {
            bail!("installation {} has no registrations", self.id);
        };
        // It may have been removed and be back since the event was fetched.
        if !wants(&registrations, &self.id, envelope) {
            ctx.sql().execute(DONE, Some(done(envelope)?)).await?;
            return Ok(true);
        }
        if closing::reader(&spec, envelope) {
            if closing::pusher(&spec.repo_id, envelope).is_none() {
                ctx.sql().execute(DONE, Some(done(envelope)?)).await?;
                return Ok(true);
            }
            if closing::pending(envelope) {
                return match self
                    .resume_closing(ctx, &spec, &loaded, envelope, waiting.attempts)
                    .await
                {
                    Ok(completed) => Ok(completed),
                    Err(error) => {
                        self.postpone(ctx, &waiting, RetryReason::Host(error), BindParam::Null)
                            .await
                    }
                };
            }
        }
        let span = tracing::info_span!(
            "extension.deliver_event",
            installation = %self.id,
            source = %envelope.source,
            seq = envelope.seq,
            kind = %envelope.kind,
        );
        tartan_telemetry::set_parent_from_traceparent(
            &span,
            envelope.traceparent.as_deref(),
            envelope.tracestate.as_deref(),
        );
        let handling = self.on_event(ctx, &spec, &loaded, &waiting);
        tracing::Instrument::instrument(handling, span).await
    }

    async fn on_event(
        &self,
        ctx: &Ctx<Self>,
        spec: &InstallationSpec,
        loaded: &Loaded,
        waiting: &Waiting,
    ) -> Result<bool> {
        let envelope = &waiting.envelope;
        let event = to_extension_event(envelope, spec);
        let limits = loaded.package.manifest.limits_for(CallEntry::Event);
        let tx = self.begin_call_tx(ctx, "ext_event", limits).await?;
        let mut env =
            self.environment(spec, loaded, CallEntry::Event, self.tx_sql(ctx, tx.clone()));
        env.git = self.git(ctx, spec, loaded, None);
        env.builds = self.builds(ctx, spec, loaded, Starter::Nobody);
        let outcome = match loaded.component.on_event(env, &event).await {
            Ok(CallOutcome {
                result: Ok(()),
                mut effects,
                ..
            }) => {
                // Bind private closing effects before preparing the public outbox.
                // A failed host lookup must not consume a guest retry budget.
                let prepared = async {
                    let batches = if closing::reader(spec, envelope) {
                        closing::bind(ctx, spec, &mut effects).await?
                    } else {
                        None
                    };
                    let prepared = self
                        .prepare_effects(spec, &loaded.package.manifest, None, effects)
                        .map_err(StageError::Rejected)?;
                    let staged = self.stage_effects_in_tx(&tx, spec, prepared).await?;
                    Ok::<_, StageError>(EventOutcome::Succeeded { staged, batches })
                }
                .await;
                prepared.unwrap_or_else(EventOutcome::from)
            }
            Ok(CallOutcome {
                result: Err(ExtensionError::Unavailable(message)),
                ..
            }) => EventOutcome::Retry(RetryReason::Unavailable(message)),
            Ok(CallOutcome {
                result: Err(error), ..
            }) => match failed(error) {
                CallReply::Failed { kind, message, .. } => {
                    EventOutcome::DeadLetter(format!("{kind}: {message}"))
                }
                CallReply::Ok(_) => EventOutcome::DeadLetter("unknown error".to_owned()),
            },
            // A trap, an exhausted limit or a timeout: the same event would fail again.
            Err(error) => EventOutcome::DeadLetter(format!("{error:#}")),
        };
        match outcome {
            EventOutcome::Succeeded { staged, batches } => {
                reach(ctx, &self.id, "handled")?;
                // Move this push to the dispatch phase in the same transaction as the read.
                // Keeping its source/seq in the inbox preserves the existing alarm and order.
                let (query, params) = if let Some(batches) = &batches {
                    let mut values = vec![param_text(closing::save(envelope, batches)?)];
                    values.extend(done(envelope)?);
                    (REPLACE, values)
                } else {
                    (DONE, done(envelope)?)
                };
                let stored = match tx.execute(query, Some(params)).await {
                    Ok(_) => tx.commit().await,
                    Err(error) => Err(error),
                };
                if let Err(error) = stored {
                    let _ = tx.rollback().await;
                    return Err(error);
                }
                reach(ctx, &self.id, "committed")?;
                self.finish_committed_effects(ctx, staged).await?;
                Ok(batches.is_none())
            }
            EventOutcome::Retry(reason) => {
                tx.rollback().await?;
                let since = match reason.plan(waiting.failing_since, now_ms()) {
                    RetryPlan::RetryHost => BindParam::Null,
                    RetryPlan::RetryGuest { since } => param_integer(since),
                    RetryPlan::DeadLetter(message) => {
                        if closing::reader(spec, envelope) {
                            self.closing_failure(
                                ctx,
                                spec,
                                loaded,
                                envelope,
                                "Could not read this push after repeated attempts.",
                            )
                            .await?;
                        }
                        self.set_aside(ctx, envelope, message).await?;
                        return Ok(true);
                    }
                };
                self.postpone(ctx, waiting, reason, since).await
            }
            EventOutcome::DeadLetter(reason) => {
                tx.rollback().await?;
                if closing::reader(spec, envelope) {
                    self.closing_failure(
                        ctx,
                        spec,
                        loaded,
                        envelope,
                        "Could not process the closing lines in this push.",
                    )
                    .await?;
                }
                self.set_aside(ctx, envelope, reason).await?;
                Ok(true)
            }
        }
    }

    /// A failed write leaves the source blocked and its safety alarm armed.
    async fn postpone(
        &self,
        ctx: &Ctx<Self>,
        waiting: &Waiting,
        reason: RetryReason,
        since: BindParam,
    ) -> Result<bool> {
        let envelope = &waiting.envelope;
        let attempts = waiting.attempts.saturating_add(1);
        let next_at = retry_at(attempts);
        tracing::warn!(installation = %self.id, source = %envelope.source,
                    seq = envelope.seq, attempts, next_at, age_ms = now_ms().saturating_sub(envelope.at_ms),
                    %reason, "deferring an inbox event");
        let saved: Result<()> = async {
            crate::faults::fail(&self.id, "save_inbox_retry")?;
            ctx.sql()
                .execute(
                    "UPDATE _tartan_inbox SET attempts = ?, next_at = ?, failing_since = ?
                             WHERE source = ? AND seq = ?",
                    Some(vec![
                        param_integer(i64::from(attempts)),
                        param_integer(next_at),
                        since,
                        param_text(envelope.source.as_str()),
                        param_integer(i64::try_from(envelope.seq)?),
                    ]),
                )
                .await?;
            Ok(())
        }
        .await;
        if let Err(error) = saved {
            // No progress has been recorded. Stop this pass so a later event
            // cannot overtake this one. The safety alarm was armed before fetching.
            if let Err(wake) = self.wake_at(ctx, next_at).await {
                tracing::warn!(installation = %self.id, %wake, "retaining inbox safety alarm");
            }
            return Err(error.context("saving extension inbox retry"));
        }
        reach(ctx, &self.id, "inbox_retry_saved")?;
        Ok(false)
    }

    /// Moves an event from the inbox to the dead letters, so the next one is handled.
    async fn set_aside(&self, ctx: &Ctx<Self>, envelope: &Envelope, reason: String) -> Result<()> {
        tracing::warn!(installation = %self.id, source = %envelope.source, seq = envelope.seq,
            %reason, "on-event failed; kept as a dead letter");
        let mut letter = done(envelope)?;
        letter.extend([
            param_text(envelope.kind.as_str()),
            param_text(reason),
            param_integer(now_ms()),
            param_text(serde_json::to_string(envelope)?),
        ]);
        let done = done(envelope)?;
        crate::sql::run_tx(ctx.sql(), "ext_dead_letter", move |tx| async move {
            tx.execute(
                "INSERT OR REPLACE INTO _tartan_dead_letters (source, seq, type, reason, at_ms, body)
                 VALUES (?, ?, ?, ?, ?, ?)",
                Some(letter),
            )
            .await?;
            tx.execute(DONE, Some(done)).await?;
            Ok(())
        })
        .await
    }
}

pub(super) const REPLACE: &str =
    "UPDATE _tartan_inbox SET body = ?, attempts = 0, next_at = 0, failing_since = NULL
     WHERE source = ? AND seq = ?";
pub(super) const DONE: &str = "DELETE FROM _tartan_inbox WHERE source = ? AND seq = ?";

/// The parameters of [`DONE`].
pub(super) fn done(envelope: &Envelope) -> Result<Vec<BindParam>> {
    Ok(vec![
        param_text(envelope.source.as_str()),
        param_integer(i64::try_from(envelope.seq)?),
    ])
}

/// When the first of what is left may be tried again.
async fn next_attempt(ctx: &Ctx<Extension>) -> Result<Option<i64>> {
    let result = ctx
        .sql()
        .query(
            "SELECT MIN(at) FROM (
                 SELECT MAX(next_at) AS at FROM _tartan_inbox GROUP BY source
                 UNION ALL
                 SELECT next_at FROM _tartan_cursors WHERE through IS NULL OR through > seq)",
            None,
        )
        .await?;
    match result.rows.first() {
        Some(row) => optional_integer(row, 0),
        None => Ok(None),
    }
}

fn retry_at(attempts: u32) -> i64 {
    let delay = RETRY
        .delay_for_failure(attempts)
        .unwrap_or(RETRY.max_interval);
    now_ms() + i64::try_from(delay.as_millis()).unwrap_or(i64::MAX / 2)
}

/// A random part of [`SPREAD_MS`].
fn spread() -> Duration {
    let mut byte = [0_u8; 1];
    let part = match getrandom::fill(&mut byte) {
        Ok(()) => u64::from(byte[0]),
        Err(_) => 0,
    };
    Duration::from_millis(SPREAD_MS * part / 255)
}

/// Sends `pull` to the actor that records the events of `source`. One that was never created, like
/// the CI ledger of a repository without builds, has none; it tells the installation of its first.
async fn pull_from(
    client: &rivetkit::client::Client,
    source: &str,
    pull: PullEvents,
) -> Result<Pulled> {
    use crate::clients::{
        existing_ci_ledger_handle, existing_extension_handle, existing_repo_handle,
    };

    let Some((kind, id)) = source.split_once(':') else {
        bail!("{source} is no source of events for an installation");
    };
    match kind {
        "repo" => ask(existing_repo_handle(client, id)?, pull).await,
        "ci_ledger" => ask(existing_ci_ledger_handle(client, id)?, pull).await,
        "extension" => ask(existing_extension_handle(client, id)?, pull).await,
        _ => bail!("{source} is no source of events for an installation"),
    }
}

async fn ask<A: Actor + Handler<PullEvents>>(
    source: crate::clients::TypedActorHandle<A>,
    pull: PullEvents,
) -> Result<Pulled> {
    if pull.through.is_none() && !source.exists().await? {
        return Ok(Pulled {
            scanned: pull.after,
            ..Pulled::default()
        });
    }
    source.send(pull).await
}

#[cfg(test)]
mod staging_tests {
    use super::*;

    #[test]
    fn host_failure_never_spends_a_guests_unavailability_budget() {
        let failure = StageError::from(anyhow!("SQL timeout"));
        let EventOutcome::Retry(reason) = EventOutcome::from(failure) else {
            panic!("host errors must keep the durable event");
        };
        assert_eq!(reason.plan(None, 42), RetryPlan::RetryHost);
        assert_eq!(reason.plan(Some(0), GIVE_UP_MS), RetryPlan::RetryHost);
    }

    #[test]
    fn consecutive_guest_refusals_keep_their_original_deadline() {
        let reason = RetryReason::Unavailable("later".to_owned());
        assert_eq!(reason.plan(None, 42), RetryPlan::RetryGuest { since: 42 });
        assert_eq!(
            reason.plan(Some(42), GIVE_UP_MS + 41),
            RetryPlan::RetryGuest { since: 42 }
        );
        assert_eq!(
            reason.plan(Some(42), GIVE_UP_MS + 42),
            RetryPlan::DeadLetter("unavailable: later".to_owned())
        );
    }

    #[test]
    fn policy_rejection_still_becomes_a_dead_letter() {
        let failure = StageError::Rejected(anyhow!("too many timers"));
        assert!(matches!(EventOutcome::from(failure),
            EventOutcome::DeadLetter(message) if message == "too many timers"));
    }
}
