//! Timer intent lives in SQLite. Rivet delivers wake-ups at least once.
//! A new generation is assigned on every replacement, including plan retries.

use super::*;
use crate::sql::{integer, now_ms};
use ulid::Ulid;

/// The original key-only action remains registered for existing databases.
/// Only rows created before the migration have an empty generation.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TimerDue {
    pub key: String,
    pub generation: String,
}

impl Action for TimerDue {
    type Output = ();
    const NAME: &'static str = "timerDue";
}

pub(super) async fn store(tx: &SqliteTransaction, timers: &BTreeMap<String, i64>) -> Result<()> {
    for (key, at) in timers {
        // Keep the last event id until its replacement is armed. Even if
        // cancellation fails, that old delivery can no longer consume the row.
        tx.execute(
            "INSERT INTO _tartan_timers (key, event_id, at_ms, generation, pending)
             VALUES (?, '', ?, ?, 1)
             ON CONFLICT (key) DO UPDATE SET at_ms = excluded.at_ms,
                 generation = excluded.generation, pending = 1 WHERE opening IS NULL",
            Some(vec![
                param_text(key.as_str()),
                param_integer(*at),
                param_text(Ulid::new().to_string()),
            ]),
        )
        .await?;
    }
    Ok(())
}

/// Only outstanding deliveries have a payload. The scheduler sees opaque
/// identifiers, never a client, credential, repository path or commit.
#[derive(Serialize, Deserialize)]
struct Opening {
    repo_id: String,
    sha: String,
    event: crate::provenance::Observation,
}

const INSERT_OPENING: &str =
    "INSERT INTO _tartan_timers (key,event_id,at_ms,generation,pending,opening)
        VALUES (?, '', ?, ?, 1, ?)";

pub(super) async fn stage_opening(
    tx: &SqliteTransaction,
    repo_id: &str,
    opening: &crate::provenance::McpOpening,
    reply: &Value,
) -> Result<bool> {
    let Some((sha, event)) = opening.event(reply)? else {
        return Ok(false);
    };
    let payload = Opening {
        repo_id: repo_id.to_owned(),
        sha: sha.to_owned(),
        event,
    };
    tx.execute(
        INSERT_OPENING,
        Some(vec![
            param_text(format!("opening:{}", Ulid::new())),
            param_integer(now_ms()),
            param_text(Ulid::new().to_string()),
            param_text(serde_json::to_string(&payload)?),
        ]),
    )
    .await?;
    Ok(true)
}

/// One pass at a time, with at most one pass waiting behind it. A commit
/// during a scan always gets a subsequent scan, even as the first exits.
#[derive(Default, Debug)]
pub(super) struct Recovery {
    running: tokio::sync::Mutex<()>,
    waiting: AtomicBool,
    verify: AtomicBool,
}

impl Recovery {
    pub(super) fn wake(self: &Arc<Self>, ctx: &Ctx<Extension>, id: &str, startup: bool) {
        if startup {
            self.verify.store(true, Ordering::Release);
        }
        if self.waiting.swap(true, Ordering::AcqRel) {
            return;
        }
        let (this, id, ctx) = (self.clone(), id.to_owned(), ctx.clone());
        ctx.clone().wait_until(async move {
            let _running = this.running.lock().await;
            this.waiting.store(false, Ordering::Release);
            let verify = this.verify.swap(false, Ordering::AcqRel);
            ctx.keep_awake(async {
                let mut delay = 1;
                while let Err(error) = schedule_pending(&ctx, &id, verify).await {
                    tracing::warn!(installation = %id, %error, delay, "timer scheduling will retry");
                    tokio::time::sleep(Duration::from_secs(delay)).await;
                    delay = (delay * 2).min(30);
                }
            }).await;
        });
    }
}

async fn schedule_pending(ctx: &Ctx<Extension>, id: &str, verify: bool) -> Result<()> {
    let rows = ctx
        .sql()
        .query(
            "SELECT key, generation, at_ms, event_id, pending FROM _tartan_timers
         WHERE pending = 1 OR ? = 1 ORDER BY at_ms",
            Some(vec![param_integer(i64::from(verify))]),
        )
        .await?;
    let mut failure = None;
    for row in &rows.rows {
        let timer = TimerDue {
            key: text(row, 0)?,
            generation: text(row, 1)?,
        };
        let at = integer(row, 2)?;
        let old = text(row, 3)?;
        let pending = integer(row, 4)? != 0;
        if let Err(error) = timer.schedule(ctx, id, at, &old, pending).await {
            tracing::warn!(installation = %id, key = %timer.key, %error, "timer is still pending");
            failure = Some(error);
        }
    }
    failure.map_or(Ok(()), Err)
}

impl TimerDue {
    fn identity(&self) -> Vec<BindParam> {
        vec![
            param_text(self.key.as_str()),
            param_text(self.generation.as_str()),
        ]
    }

    async fn schedule(
        &self,
        ctx: &Ctx<Extension>,
        id: &str,
        at: i64,
        old: &str,
        pending: bool,
    ) -> Result<()> {
        if !pending && !old.is_empty() && ctx.schedule().get(old).await?.is_some() {
            return Ok(());
        }
        let args = rivetkit::action::encode_positional(self)?;
        let due = crate::clock::real_time_ms(services()?.clock.as_ref(), at);
        crate::faults::fail(id, "timer_schedule")?;
        let event = ctx.schedule().at(due, Self::NAME, &args).await?;
        // A crash here can leave two schedules for one generation. The
        // conditional delete in the call transaction permits only one effect.
        crate::faults::fail(id, "timer_scheduled")?;
        let mut values = vec![param_text(event.as_str())];
        values.extend(self.identity());
        let updated = ctx.sql().execute(
            "UPDATE _tartan_timers SET event_id = ?, pending = 0 WHERE key = ? AND generation = ?",
            Some(values),
        ).await?;
        let cancel = if updated.changes == 1 { old } else { &event };
        if !cancel.is_empty()
            && crate::faults::fail(id, "timer_cancel").is_ok()
            && let Err(error) = ctx.schedule().cancel(cancel).await
        {
            tracing::debug!(installation = %id, %error, "superseded timer may still arrive");
        }
        Ok(())
    }

    async fn discard(&self, ctx: &Ctx<Extension>) -> Result<()> {
        ctx.sql()
            .execute(
                "DELETE FROM _tartan_timers WHERE key = ? AND generation = ?",
                Some(self.identity()),
            )
            .await?;
        Ok(())
    }

    async fn defer(&self, ctx: &Ctx<Extension>) -> Result<()> {
        let mut values = vec![
            param_integer(now_ms().saturating_add(TIMER_RETRY_MS)),
            param_text(Ulid::new().to_string()),
        ];
        values.extend(self.identity());
        ctx.sql()
            .execute(
                "UPDATE _tartan_timers SET at_ms = ?, generation = ?, pending = 1
             WHERE key = ? AND generation = ?",
                Some(values),
            )
            .await?;
        Ok(())
    }
}

impl Handler<Timer> for Extension {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: Timer) -> Result<()> {
        self.deliver_timer(
            &ctx,
            TimerDue {
                key: action.key,
                generation: String::new(),
            },
        )
        .await
    }
}

impl Handler<TimerDue> for Extension {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: TimerDue) -> Result<()> {
        self.deliver_timer(&ctx, action).await
    }
}

impl Extension {
    async fn deliver_timer(&self, ctx: &Ctx<Self>, timer: TimerDue) -> Result<()> {
        let caller = CallerSpan::of(ctx);
        trace_actor_rpc(caller, "extension", Timer::NAME, async move {
            if let Err(error) = self.fire_timer(ctx, &timer).await {
                tracing::warn!(installation = %self.id, key = %timer.key, %error,
                    "host failed to handle a timer, deferring its generation");
                // If SQLite itself is unavailable the desired row is still
                // durable. Retry the conditional update until it can be stored.
                let (ctx, recovery, id) = (ctx.clone(), self.timers.clone(), self.id.clone());
                ctx.clone().wait_until(async move {
                    ctx.keep_awake(async {
                        let mut delay = 1;
                        while let Err(error) = timer.defer(&ctx).await {
                            tracing::warn!(installation = %id, %error, "could not defer timer");
                            tokio::time::sleep(Duration::from_secs(delay)).await;
                            delay = (delay * 2).min(30);
                        }
                        recovery.wake(&ctx, &id, false);
                    })
                    .await;
                });
            }
            Ok(())
        })
        .await
    }

    async fn fire_timer(&self, ctx: &Ctx<Self>, timer: &TimerDue) -> Result<()> {
        // Skip obsolete deliveries without contacting the repository. The
        // delete below fences replacements that race the plan lookup.
        let rows = ctx
            .sql()
            .query(
                "SELECT opening FROM _tartan_timers WHERE key = ? AND generation = ?",
                Some(timer.identity()),
            )
            .await?;
        let Some(row) = rows.rows.first() else {
            return Ok(());
        };
        if let Some(payload) = crate::sql::optional_text(row, 0)? {
            // Never ask the guest to reconstruct an opening from today's head.
            // Discard only after the leased write (or exact replay) succeeds.
            anyhow::ensure!(crate::provenance::enabled(), "agent notes paused");
            let opening: Opening = serde_json::from_str(&payload)?;
            let location = branch_updates::git_location(&ctx.client()?, &opening.repo_id).await?;
            crate::provenance::record_opening(&location, &opening.sha, &opening.event).await?;
            return timer.discard(ctx).await;
        }
        if !self.ask_plan(ctx).await? {
            return timer.discard(ctx).await;
        }
        let _call = self.write_calls("on-timer").await;
        let (spec, loaded) = self.installed(ctx).await?;
        let limits = loaded.package.manifest.limits_for(CallEntry::Timer);
        let tx = self.begin_call_tx(ctx, "ext_timer", limits).await?;
        let call = async {
            let claim = tx
                .execute(
                    "DELETE FROM _tartan_timers WHERE key = ? AND generation = ? AND opening IS NULL",
                    Some(timer.identity()),
                )
                .await?;
            if claim.changes != 1 {
                return Ok(None);
            }
            let mut env = self.environment(
                &spec,
                &loaded,
                CallEntry::Timer,
                self.tx_sql(ctx, tx.clone()),
            );
            env.git = self.git(ctx, &spec, &loaded, None);
            env.builds = self.builds(ctx, &spec, &loaded, Starter::Timer);
            let outcome = loaded.component.on_timer(env, &timer.key).await?;
            outcome
                .result
                .map_err(|error| StageError::Rejected(anyhow!("{error:?}")))?;
            let prepared = self
                .prepare_effects(&spec, &loaded.package.manifest, None, outcome.effects)
                .map_err(StageError::Rejected)?;
            self.stage_effects_in_tx(&tx, &spec, prepared)
                .await
                .map(Some)
        }
        .await;
        match call {
            Ok(Some(staged)) => {
                if let Err(error) = tx.commit().await {
                    let _ = tx.rollback().await;
                    return Err(error);
                }
                self.finish_committed_effects(ctx, staged).await
            }
            Ok(None) => tx.rollback().await,
            Err(StageError::Rejected(error)) => {
                tx.rollback().await?;
                tracing::warn!(installation = %self.id, key = %timer.key, %error, "guest rejected timer");
                timer.discard(ctx).await
            }
            Err(StageError::Host(error)) => {
                let _ = tx.rollback().await;
                Err(error)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actors::{Columns, setup_sql};
    use crate::provenance::{McpOpening, Note};

    #[test]
    fn upgrade_and_replay_only_the_committed_opening() -> Result<()> {
        let mut db = rusqlite::Connection::open_in_memory()?;
        db.execute_batch("CREATE TABLE _tartan_timers(key TEXT PRIMARY KEY,event_id TEXT NOT NULL,at_ms INTEGER NOT NULL,generation TEXT NOT NULL,pending INTEGER NOT NULL);
          INSERT INTO _tartan_timers VALUES ('guest','old',100,'g',0)")?;
        let mut columns = Columns::new();
        columns.insert(
            "_tartan_timers".into(),
            ["key", "event_id", "at_ms", "generation", "pending"]
                .into_iter()
                .map(str::to_owned)
                .collect(),
        );
        db.execute_batch(&setup_sql(SETUP, &columns, "_tartan_schema_test")?)?;
        assert_eq!(
            db.query_row(
                "SELECT event_id FROM _tartan_timers WHERE opening IS NULL",
                [],
                |row| row.get::<_, String>(0)
            )?,
            "old"
        );
        let client = McpOpening {
            client: Some("codex".into()),
            version: Some("1.2".into()),
        };
        let mut reply =
            json!({"created":true,"pull":{"number":1,"created_ms":123,"head_sha":"a".repeat(40)}});
        let (sha, event) = client
            .event(&reply)?
            .ok_or_else(|| anyhow!("missing opening"))?;
        let payload = serde_json::to_string(&Opening {
            repo_id: "repo".into(),
            sha: sha.into(),
            event,
        })?;
        for commit in [false, true] {
            let tx = db.transaction()?;
            tx.execute(
                INSERT_OPENING,
                rusqlite::params!["opening:1", 123, "generation", payload],
            )?;
            if commit {
                tx.commit()?;
            } else {
                tx.rollback()?;
            }
            assert_eq!(
                db.query_row(
                    "SELECT count(*) FROM _tartan_timers WHERE pending=1",
                    [],
                    |row| row.get::<_, i64>(0)
                )?,
                i64::from(commit)
            );
        }
        reply["created"] = json!(false);
        reply["pull"]["head_sha"] = json!("b".repeat(40));
        assert!(McpOpening::default().event(&reply)?.is_none());
        let saved: String = db.query_row(
            "SELECT opening FROM _tartan_timers WHERE pending=1",
            [],
            |row| row.get(0),
        )?;
        let recovered: Opening = serde_json::from_str(&saved)?;
        assert_eq!(recovered.sha, "a".repeat(40));
        assert_eq!(recovered.event.at_ms, 123);
        let mut note = Note::decode(&recovered.sha, None)?;
        assert!(note.append(&recovered.event)?.is_some());
        assert!(note.append(&recovered.event)?.is_none());
        assert_eq!(note.opening_client(1).as_deref(), Some("codex"));
        Ok(())
    }

    #[test]
    fn fresh_schema_and_unknown_clients() -> Result<()> {
        let db = rusqlite::Connection::open_in_memory()?;
        db.execute_batch(&setup_sql(SETUP, &Columns::new(), "_tartan_schema_test")?)?;
        db.prepare(INSERT_OPENING)?;
        let reply =
            json!({"created":true,"pull":{"number":7,"head_sha":"a".repeat(40),"created_ms":1}});
        let (_, event) = McpOpening::default()
            .event(&reply)?
            .ok_or_else(|| anyhow!("missing opening"))?;
        assert_eq!(event.client, None);
        assert!(
            McpOpening {
                client: Some("token:tartan-mcp".into()),
                version: None
            }
            .event(&reply)
            .is_err()
        );
        let mut fork = reply;
        fork["pull"]["source"] = json!("elsewhere");
        assert!(McpOpening::default().event(&fork)?.is_none());
        Ok(())
    }
}
