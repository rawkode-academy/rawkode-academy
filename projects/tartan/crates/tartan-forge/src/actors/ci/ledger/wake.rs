//! Reconciliation cadence and crash-safe wake replacement. The work query and
//! idle cancellation share a lock with requests posted after an admission.

use super::*;
use crate::clock::real_time_ms;
use std::time::Duration;
use tokio::sync::Mutex;

#[derive(Default, Debug)]
pub(super) struct Wake {
    change: Mutex<()>,
    recovery: Arc<Mutex<()>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Plan {
    Idle,
    After(i64),
}

/// None means startup, when work should resume immediately. Failed reads
/// propagate to recovery without ever producing an idle decision.
fn plan(active: usize, held: Option<u32>) -> Plan {
    match held {
        _ if active == 0 => Plan::Idle,
        None => Plan::After(0),
        Some(n) if active <= n as usize => Plan::After(HELD_POLL_MS),
        Some(_) => Plan::After(RECONCILE_POLL_MS),
    }
}

struct Alarm {
    id: String,
    at: i64,
}

trait Scheduler: Sync {
    async fn current(&self) -> Result<Option<Alarm>>;
    async fn create(&self, at: i64) -> Result<String>;
    async fn remember(&self, id: &str, at: i64) -> Result<()>;
    async fn cancel(&self, id: &str) -> Result<()>;
}

async fn replace(scheduler: &impl Scheduler, now: i64, at: i64) -> Result<()> {
    let old = scheduler.current().await?;
    if old
        .as_ref()
        .is_some_and(|event| event.at > now && event.at <= at)
    {
        return Ok(());
    }
    // If either write fails the old wake is still usable. Duplicate wake-ups
    // are safe because the ledger serializes reconciliation and fences work.
    let next = scheduler.create(at).await?;
    scheduler.remember(&next, at).await?;
    if let Some(old) = old
        && old.id != next
    {
        scheduler.cancel(&old.id).await?;
    }
    Ok(())
}

impl Scheduler for Ctx<CiLedger> {
    async fn current(&self) -> Result<Option<Alarm>> {
        let stored = self
            .sql()
            .query(
                "SELECT event_id, at FROM ci_reconcile_schedule WHERE id = 1",
                None,
            )
            .await?;
        let Some(row) = stored.rows.first() else {
            return Ok(None);
        };
        let id = text(row, 0)?;
        if self.schedule().get(&id).await?.is_none() {
            return Ok(None);
        }
        Ok(Some(Alarm {
            id,
            at: integer(row, 1)?,
        }))
    }

    async fn create(&self, at: i64) -> Result<String> {
        let real = real_time_ms(services()?.clock.as_ref(), at);
        let args = rivetkit::action::encode_positional(&ReconcileCi {
            sync_repo_events: true,
        })?;
        self.schedule().at(real, ReconcileCi::NAME, &args).await
    }

    async fn remember(&self, id: &str, at: i64) -> Result<()> {
        self.sql()
            .execute(
                "INSERT INTO ci_reconcile_schedule (id, event_id, at) VALUES (1, ?, ?)
             ON CONFLICT (id) DO UPDATE SET event_id = excluded.event_id, at = excluded.at",
                Some(vec![param_text(id), param_integer(at)]),
            )
            .await?;
        Ok(())
    }

    async fn cancel(&self, id: &str) -> Result<()> {
        self.schedule().cancel(id).await?;
        Ok(())
    }
}

fn report(repo_id: &str, stage: &'static str, error: &anyhow::Error) {
    tracing::warn!(%repo_id, stage, %error, "CI reconciliation needs another wake");
    tartan_telemetry::metrics().record_ci_wake_failure(stage);
}

impl CiLedger {
    async fn work(&self, ctx: &Ctx<Self>, held: Option<u32>) -> Result<Plan> {
        if !services()?.ci_runner.availability().is_enabled() {
            return Ok(Plan::Idle);
        }
        crate::faults::reach(ctx, &self.repo_id, "ci_work_query")?;
        let active = match held {
            None | Some(0) => usize::from(self.has_active_attempts(ctx).await?),
            Some(n) => self.active_count(ctx, n).await?,
        };
        Ok(plan(active, held))
    }

    pub(super) async fn schedule_work(&self, ctx: &Ctx<Self>, held: Option<u32>) -> Result<()> {
        let _lock = self.wake.change.lock().await;
        match self
            .work(ctx, held)
            .await
            .inspect_err(|err| report(&self.repo_id, "work_query", err))?
        {
            Plan::Idle => {
                if let Some(old) = ctx.current().await? {
                    Scheduler::cancel(ctx, &old.id).await?;
                }
                ctx.sql()
                    .execute("DELETE FROM ci_reconcile_schedule WHERE id = 1", None)
                    .await?;
                Ok(())
            }
            Plan::After(delay) => {
                let now = now_ms();
                replace(ctx, now, now.saturating_add(delay))
                    .await
                    .inspect_err(|err| report(&self.repo_id, "replace", err))
            }
        }
    }

    pub(super) async fn retry_reconcile(
        &self,
        ctx: &Ctx<Self>,
        stage: &'static str,
        error: &anyhow::Error,
    ) {
        report(&self.repo_id, stage, error);
        self.reconcile_soon(ctx, now_ms().saturating_add(RECONCILE_RETRY_MS))
            .await;
    }

    /// Committed work must not be reported as rejected because scheduling
    /// failed. Request its wake without another potentially failing work query.
    pub(super) async fn reconcile_soon(&self, ctx: &Ctx<Self>, at: i64) {
        let _lock = self.wake.change.lock().await;
        if let Err(error) = replace(ctx, now_ms(), at).await {
            report(&self.repo_id, "schedule", &error);
            self.recover_wake(ctx);
        }
    }

    /// One worker per ledger retries the scheduler directly without depending
    /// on a functioning application database. An untracked rescue event runs
    /// at most one extra serialized pass. Restart also rechecks durable work.
    fn recover_wake(&self, ctx: &Ctx<Self>) {
        let Ok(permit) = self.wake.recovery.clone().try_lock_owned() else {
            return;
        };
        let ctx = ctx.clone();
        let repo = self.repo_id.clone();
        ctx.clone().wait_until(async move {
            let _permit = permit;
            ctx.keep_awake(async {
                let due = now_ms().saturating_add(RECONCILE_RETRY_MS);
                let mut delay = 1;
                loop {
                    match Scheduler::create(&ctx, due.max(now_ms())).await {
                        Ok(_) => return,
                        Err(error) => report(&repo, "recovery", &error),
                    }
                    tokio::time::sleep(Duration::from_secs(delay)).await;
                    delay = (delay * 2).min(30);
                }
            })
            .await;
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[test]
    fn idle_startup_held_and_active_work_have_distinct_cadences() {
        assert_eq!(plan(0, None), Plan::Idle);
        assert_eq!(plan(1, None), Plan::After(0));
        assert_eq!(plan(1, Some(1)), Plan::After(HELD_POLL_MS));
        assert_eq!(plan(2, Some(1)), Plan::After(RECONCILE_POLL_MS));
    }

    struct Fake {
        fail: &'static str,
        calls: Mutex<Vec<&'static str>>,
    }

    impl Fake {
        fn step(&self, name: &'static str) -> Result<()> {
            self.calls.lock().expect("calls").push(name);
            anyhow::ensure!(self.fail != name, "injected {name} failure");
            Ok(())
        }
    }

    impl Scheduler for Fake {
        async fn current(&self) -> Result<Option<Alarm>> {
            self.step("read")?;
            Ok(Some(Alarm {
                id: "old".into(),
                at: 200,
            }))
        }
        async fn create(&self, _: i64) -> Result<String> {
            self.step("create")?;
            Ok("next".into())
        }
        async fn remember(&self, _: &str, _: i64) -> Result<()> {
            self.step("remember")
        }
        async fn cancel(&self, id: &str) -> Result<()> {
            assert_eq!(id, "old");
            self.step("cancel")
        }
    }

    #[tokio::test]
    async fn never_cancel_the_old_alarm_before_both_replacement_writes() {
        for fail in ["read", "create", "remember", "cancel", "none"] {
            let fake = Fake {
                fail,
                calls: Mutex::default(),
            };
            assert_eq!(replace(&fake, 10, 100).await.is_ok(), fail == "none");
            let calls = fake.calls.into_inner().expect("calls");
            if matches!(fail, "none" | "cancel") {
                assert_eq!(calls, ["read", "create", "remember", "cancel"]);
            } else {
                assert!(!calls.contains(&"cancel"));
            }
        }
        let fake = Fake {
            fail: "none",
            calls: Mutex::default(),
        };
        replace(&fake, 10, 300).await.expect("already armed");
        assert_eq!(fake.calls.into_inner().expect("calls"), ["read"]);
    }
}
