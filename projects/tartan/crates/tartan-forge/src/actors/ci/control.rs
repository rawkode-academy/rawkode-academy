//! The forge-wide [`CiControl`] actor (keyed by `forge_id`): global stop/drain switch,
//! global `max_concurrent` limit, and expirable concurrency lease slots.

use std::sync::Arc;

use anyhow::{Result, bail};
use async_trait::async_trait;
use rivetkit::prelude::*;
use rivetkit::{Handler, action};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::actors::ci::ledger::CancelCiRun;
use crate::actors::{CallerSpan, trace_actor_rpc};
use crate::actors::{Destroy, add_column, apply_schema, key_id};
use crate::clients::ci_ledger_handle;
use crate::event_log::{EVENT_LOG_SCHEMA, ReadEvents, ReadRecentEvents, append, read, read_recent};
use crate::outbox::{Flush, Outbox, SubscriberSource};
use crate::services::services;
use crate::sql::{
    integer, now_ms, optional_text, param_integer, param_optional_text, param_text, text,
};

/// How long a free slot is kept for a waiting repository that has stopped asking. Its ledger asks
/// every 5 seconds while it has something to start.
const WAITER_KEEPS_SLOT_MS: i64 = 30_000;
/// How long a repository that has stopped asking keeps its place in the line.
const WAITER_KEEPS_PLACE_MS: i64 = 300_000;

/// Forge-wide CI control actor (keyed by `forge_id`).
#[derive(Debug)]
pub struct CiControl {
    forge_id: String,
    outbox: Arc<Outbox>,
}

const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS ci_control_state (
        id INTEGER PRIMARY KEY CHECK (id = 1),
        admissions_enabled INTEGER NOT NULL DEFAULT 1,
        drain_cancel_inflight INTEGER NOT NULL DEFAULT 0,
        max_concurrent INTEGER NOT NULL DEFAULT 1 CHECK (max_concurrent >= 1),
        updated_at_ms INTEGER NOT NULL,
        updated_by TEXT
    );
    CREATE TABLE IF NOT EXISTS ci_control_config (
        id INTEGER PRIMARY KEY CHECK (id = 1),
        last_configured_max INTEGER NOT NULL CHECK (last_configured_max >= 1)
    );
    CREATE TABLE IF NOT EXISTS ci_lease_slots (
        lease_token TEXT PRIMARY KEY,
        repo_id TEXT NOT NULL,
        run_id TEXT NOT NULL,
        attempt_id TEXT NOT NULL UNIQUE,
        acquired_at_ms INTEGER NOT NULL,
        expires_at_ms INTEGER NOT NULL,
        pool TEXT
    );
    CREATE INDEX IF NOT EXISTS ci_lease_slots_by_expiry ON ci_lease_slots (expires_at_ms);
    CREATE TABLE IF NOT EXISTS ci_slot_waiters (
        repo_id TEXT PRIMARY KEY,
        since_ms INTEGER NOT NULL,
        asked_at_ms INTEGER NOT NULL
    );
";

/// Current forge-wide CI admissions and concurrency state.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CiAdmissionsStatus {
    /// Whether new CI attempts may be dispatched.
    pub admissions_enabled: bool,
    /// Whether disabling admissions also cancels currently in-flight attempts.
    pub drain_cancel_inflight: bool,
    /// Maximum concurrent CI attempts allowed forge-wide.
    pub max_concurrent: u32,
    /// Number of currently active (non-expired) concurrency lease slots.
    pub active_slots: u32,
    /// Timestamp of the last admissions update (milliseconds since Unix epoch).
    pub updated_at_ms: i64,
    /// Actor that last modified admissions, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_by: Option<String>,
}

/// One active concurrency lease held by a CI attempt.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CiLeaseSlot {
    /// Fencing lease token.
    pub lease_token: String,
    /// Immutable repository actor id.
    pub repo_id: String,
    /// Run id.
    pub run_id: String,
    /// Attempt id.
    pub attempt_id: String,
    /// Acquisition time in milliseconds since Unix epoch.
    pub acquired_at_ms: i64,
    /// Expiration time in milliseconds since Unix epoch.
    pub expires_at_ms: i64,
    /// Optional Rivet placement pool owning the repository's `CiLedger` actor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pool: Option<String>,
}

/// Result of attempting to acquire a concurrency lease slot.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum SlotAcquireResult {
    /// Lease slot granted (or idempotently renewed for the same attempt and token).
    Acquired {
        /// Expiration timestamp in milliseconds since Unix epoch.
        expires_at_ms: i64,
    },
    /// Admissions are currently paused/stopped.
    AdmissionsDisabled,
    /// No slot is free, or repositories that have waited longer come first.
    CapacityFull {
        /// Number of currently active slots.
        active: u32,
        /// Configured forge-wide limit.
        max_concurrent: u32,
    },
}

/// Queries the current forge-wide CI admissions and concurrency state.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct GetCiAdmissions {}

impl Action for GetCiAdmissions {
    type Output = CiAdmissionsStatus;

    const NAME: &'static str = "getCiAdmissions";
}

/// Updates the global CI admissions / drain switch and optional `max_concurrent` cap.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SetCiAdmissions {
    /// Whether new CI attempts may be admitted.
    pub admissions_enabled: bool,
    /// When `admissions_enabled` is false, whether to actively cancel all in-flight attempts.
    #[serde(default)]
    pub drain_cancel_inflight: bool,
    /// Optional updated forge-wide concurrency cap (`>= 1`).
    #[serde(default)]
    pub max_concurrent: Option<u32>,
    /// Account / principal making the change.
    pub actor: String,
}

impl Action for SetCiAdmissions {
    type Output = CiAdmissionsStatus;

    const NAME: &'static str = "setCiAdmissions";
}

/// Acquires an expirable forge-wide concurrency slot for a CI attempt. A free slot goes to the
/// waiting repository with the fewest slots in use, and among those to the one that has waited
/// longest since it was last given one.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AcquireCiSlot {
    /// Immutable repository actor id.
    pub repo_id: String,
    /// Run id.
    pub run_id: String,
    /// Attempt id.
    pub attempt_id: String,
    /// Fencing lease token.
    pub lease_token: String,
    /// Lease duration in milliseconds (`>= 1000`).
    pub lease_ttl_ms: i64,
    /// Optional Rivet placement pool owning the repository's `CiLedger` actor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pool: Option<String>,
}

impl Action for AcquireCiSlot {
    type Output = SlotAcquireResult;

    const NAME: &'static str = "acquireCiSlot";
}

/// Renews an existing non-expired lease slot. Returns `true` if the lease is still valid.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RenewCiSlot {
    /// Fencing lease token.
    pub lease_token: String,
    /// Additional TTL from now in milliseconds.
    pub lease_ttl_ms: i64,
}

impl Action for RenewCiSlot {
    type Output = bool;

    const NAME: &'static str = "renewCiSlot";
}

/// Accounts for an already allocated machine pending destruction. This
/// action can never authorize a runner, even when admissions are closed.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RetainCleanupSlot {
    pub(crate) slot: AcquireCiSlot,
}

impl Action for RetainCleanupSlot {
    type Output = ();

    const NAME: &'static str = "retainCleanupSlot";
}

/// Releases a held lease slot (idempotent).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ReleaseCiSlot {
    /// Fencing lease token.
    pub lease_token: String,
}

impl Action for ReleaseCiSlot {
    type Output = ();

    const NAME: &'static str = "releaseCiSlot";
}

/// Lists all currently active (non-expired) lease slots.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ListCiSlots {}

impl Action for ListCiSlots {
    type Output = Vec<CiLeaseSlot>;

    const NAME: &'static str = "listCiSlots";
}

type CiControlActions = (
    GetCiAdmissions,
    SetCiAdmissions,
    AcquireCiSlot,
    RenewCiSlot,
    RetainCleanupSlot,
    ReleaseCiSlot,
    ListCiSlots,
    ReadEvents,
    ReadRecentEvents,
    Flush,
    Destroy,
);

#[async_trait]
impl Actor for CiControl {
    type Input = ();
    type Actions = CiControlActions;
    type Events = ();
    type ConnParams = ();
    type Action = action::Raw;

    crate::actors::note_callers!();

    async fn create(ctx: &Ctx<Self>) -> Result<Self> {
        apply_schema(ctx.sql(), EVENT_LOG_SCHEMA).await?;
        apply_schema(ctx.sql(), SCHEMA).await?;
        add_column(ctx.sql(), "ci_lease_slots", "pool", "TEXT").await?;
        let forge_id = key_id(ctx.key())?;
        let outbox = Outbox::new(format!("ci_control:{forge_id}"));
        Ok(Self { forge_id, outbox })
    }

    async fn on_start(self: Arc<Self>, ctx: Ctx<Self>) -> Result<()> {
        self.outbox.flush_later(&ctx, SubscriberSource::Forge);
        Ok(())
    }
}

impl CiControl {
    fn source(&self) -> String {
        format!("ci_control:{}", self.forge_id)
    }

    fn configured_max_concurrent() -> u32 {
        services()
            .ok()
            .and_then(|s| s.ci_config.as_ref())
            .map_or(1, |c| c.max_concurrent.max(1))
    }

    async fn ensure_row(tx: &rivetkit::SqliteTransaction) -> Result<()> {
        let configured_max = i64::from(Self::configured_max_concurrent());
        let now = now_ms();
        tx.execute(
            "INSERT OR IGNORE INTO ci_control_state
             (id, admissions_enabled, drain_cancel_inflight, max_concurrent, updated_at_ms, updated_by)
             VALUES (1, 1, 0, ?, ?, NULL)",
            Some(vec![param_integer(configured_max), param_integer(now)]),
        )
        .await?;

        let prev_cfg = tx
            .execute(
                "SELECT last_configured_max FROM ci_control_config WHERE id = 1",
                None,
            )
            .await?
            .rows
            .first()
            .map(|r| integer(r, 0))
            .transpose()?;

        match prev_cfg {
            None => {
                // First time tracking config baseline: update max_concurrent if no operator has
                // overridden it yet, and record the baseline so future config changes apply.
                tx.execute(
                    "UPDATE ci_control_state
                     SET max_concurrent = ?, updated_at_ms = ?
                     WHERE id = 1 AND updated_by IS NULL AND max_concurrent != ?",
                    Some(vec![
                        param_integer(configured_max),
                        param_integer(now),
                        param_integer(configured_max),
                    ]),
                )
                .await?;
                tx.execute(
                    "INSERT INTO ci_control_config (id, last_configured_max) VALUES (1, ?)",
                    Some(vec![param_integer(configured_max)]),
                )
                .await?;
            }
            Some(last) if last != configured_max => {
                // Deployment config changed `ci.max_concurrent`: apply the new configured limit.
                tx.execute(
                    "UPDATE ci_control_state
                     SET max_concurrent = ?, updated_at_ms = ?
                     WHERE id = 1",
                    Some(vec![param_integer(configured_max), param_integer(now)]),
                )
                .await?;
                tx.execute(
                    "UPDATE ci_control_config SET last_configured_max = ? WHERE id = 1",
                    Some(vec![param_integer(configured_max)]),
                )
                .await?;
            }
            Some(_) => {}
        }
        Ok(())
    }

    async fn prune_expired(tx: &rivetkit::SqliteTransaction, now: i64) -> Result<()> {
        tx.execute(
            "DELETE FROM ci_lease_slots WHERE expires_at_ms <= ?",
            Some(vec![param_integer(now)]),
        )
        .await?;
        Ok(())
    }

    /// Puts `repo_id` in the line for a slot, if it isn't there, and answers whether one of the
    /// `free` slots is its turn. Without a line, a ledger that ends a build and starts its next in
    /// one reconcile would always take its own slot back. Slots in use count first: by the wait
    /// alone, a repository with long builds ends up with nearly every slot.
    async fn is_next(
        tx: &rivetkit::SqliteTransaction,
        repo_id: &str,
        free: u32,
        now: i64,
    ) -> Result<bool> {
        tx.execute(
            "DELETE FROM ci_slot_waiters WHERE asked_at_ms <= ?",
            Some(vec![param_integer(
                now.saturating_sub(WAITER_KEEPS_PLACE_MS),
            )]),
        )
        .await?;
        tx.execute(
            "INSERT INTO ci_slot_waiters (repo_id, since_ms, asked_at_ms) VALUES (?1, ?2, ?2)
             ON CONFLICT (repo_id) DO UPDATE SET asked_at_ms = excluded.asked_at_ms",
            Some(vec![param_text(repo_id), param_integer(now)]),
        )
        .await?;
        let ahead = tx
            .execute(
                "WITH line AS (
                     SELECT repo_id, since_ms, asked_at_ms,
                            (SELECT COUNT(*) FROM ci_lease_slots slot
                             WHERE slot.repo_id = waiter.repo_id) AS in_use
                     FROM ci_slot_waiters waiter
                 )
                 SELECT COUNT(*) FROM line other
                 JOIN line me ON me.repo_id = ?1
                 WHERE other.asked_at_ms > ?2
                   AND (other.in_use, other.since_ms, other.repo_id)
                     < (me.in_use, me.since_ms, me.repo_id)",
                Some(vec![
                    param_text(repo_id),
                    param_integer(now.saturating_sub(WAITER_KEEPS_SLOT_MS)),
                ]),
            )
            .await?;
        let ahead = ahead.rows.first().map(|row| integer(row, 0)).transpose()?;
        Ok(ahead.unwrap_or(0) < i64::from(free))
    }

    async fn read_status(tx: &rivetkit::SqliteTransaction) -> Result<CiAdmissionsStatus> {
        Self::ensure_row(tx).await?;
        let now = now_ms();
        Self::prune_expired(tx, now).await?;
        let state = tx
            .execute(
                "SELECT admissions_enabled, drain_cancel_inflight, max_concurrent, updated_at_ms, updated_by
                 FROM ci_control_state WHERE id = 1",
                None,
            )
            .await?;
        let row = state
            .rows
            .first()
            .ok_or_else(|| anyhow::anyhow!("missing ci_control_state row"))?;
        let active_row = tx
            .execute("SELECT COUNT(*) FROM ci_lease_slots", None)
            .await?;
        let active_count = active_row
            .rows
            .first()
            .map(|r| integer(r, 0))
            .transpose()?
            .unwrap_or(0);
        Ok(CiAdmissionsStatus {
            admissions_enabled: integer(row, 0)? != 0,
            drain_cancel_inflight: integer(row, 1)? != 0,
            max_concurrent: u32::try_from(integer(row, 2)?.max(1))?,
            active_slots: u32::try_from(active_count.max(0))?,
            updated_at_ms: integer(row, 3)?,
            updated_by: optional_text(row, 4)?,
        })
    }
}

impl Handler<GetCiAdmissions> for CiControl {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        _action: GetCiAdmissions,
    ) -> Result<CiAdmissionsStatus> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "ci_control", GetCiAdmissions::NAME, async move {
            crate::sql::run_tx(ctx.sql(), "get_ci_admissions", |tx| async move {
                Self::read_status(&tx).await
            })
            .await
        })
        .await
    }
}

impl Handler<SetCiAdmissions> for CiControl {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        action: SetCiAdmissions,
    ) -> Result<CiAdmissionsStatus> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "ci_control", SetCiAdmissions::NAME, async move {
            if let Some(max) = action.max_concurrent
                && max == 0
            {
                bail!("max_concurrent must be >= 1");
            }
            let source = self.source();
            let actor = action.actor.clone();
            let drain = !action.admissions_enabled && action.drain_cancel_inflight;

            let (status, to_cancel) =
                crate::sql::run_tx(ctx.sql(), "set_ci_admissions", move |tx| async move {
                    Self::ensure_row(&tx).await?;
                    let now = now_ms();
                    Self::prune_expired(&tx, now).await?;
                    let current = Self::read_status(&tx).await?;
                    let max_concurrent = action.max_concurrent.unwrap_or(current.max_concurrent);

                    tx.execute(
                        "UPDATE ci_control_state
                         SET admissions_enabled = ?, drain_cancel_inflight = ?, max_concurrent = ?,
                             updated_at_ms = ?, updated_by = ?
                         WHERE id = 1",
                        Some(vec![
                            param_integer(i64::from(action.admissions_enabled)),
                            param_integer(i64::from(drain)),
                            param_integer(i64::from(max_concurrent)),
                            param_integer(now),
                            param_optional_text(Some(actor.clone())),
                        ]),
                    )
                    .await?;

                    append(
                        &tx,
                        &source,
                        "ci.admissions.changed",
                        json!({
                            "admissions_enabled": action.admissions_enabled,
                            "drain_cancel_inflight": drain,
                            "max_concurrent": max_concurrent,
                            "actor": actor,
                        }),
                    )
                    .await?;

                    let mut to_cancel = Vec::new();
                    if drain {
                        let rows = tx
                            .execute(
                                "SELECT DISTINCT repo_id, run_id, pool FROM ci_lease_slots",
                                None,
                            )
                            .await?;
                        for row in &rows.rows {
                            to_cancel.push((text(row, 0)?, text(row, 1)?, optional_text(row, 2)?));
                        }
                    }

                    let updated = Self::read_status(&tx).await?;
                    Ok((updated, to_cancel))
                })
                .await?;

            tartan_telemetry::metrics().record_ci_slots(status.max_concurrent, None);
            self.outbox.flush_later(&ctx, SubscriberSource::Forge);

            if drain
                && !to_cancel.is_empty()
                && let Ok(client) = ctx.client()
            {
                for (repo_id, run_id, pool) in to_cancel {
                    match ci_ledger_handle(&client, &repo_id, pool) {
                        Ok(handle) => {
                            if let Err(error) = handle
                                .send(CancelCiRun {
                                    run_id: run_id.clone(),
                                    requested_by: action.actor.clone(),
                                    reason: Some("cancelled by forge admissions drain".to_owned()),
                                })
                                .await
                            {
                                tracing::warn!(
                                    %repo_id,
                                    %run_id,
                                    %error,
                                    "failed to signal inflight CI run cancellation during drain"
                                );
                            }
                        }
                        Err(error) => {
                            tracing::warn!(
                                %repo_id,
                                %run_id,
                                %error,
                                "could not open ci_ledger handle during drain"
                            );
                        }
                    }
                }
            }

            // Re-read status in case drain cancellations already released slots.
            crate::sql::run_tx(
                ctx.sql(),
                "get_ci_admissions_after_drain",
                |tx| async move { Self::read_status(&tx).await },
            )
            .await
            .or(Ok(status))
        })
        .await
    }
}

impl Handler<AcquireCiSlot> for CiControl {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        action: AcquireCiSlot,
    ) -> Result<SlotAcquireResult> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "ci_control", AcquireCiSlot::NAME, async move {
            let ttl = action.lease_ttl_ms.max(1_000);
            let asked = crate::sql::run_tx(ctx.sql(), "acquire_ci_slot", move |tx| async move {
                Self::ensure_row(&tx).await?;
                let now = now_ms();
                Self::prune_expired(&tx, now).await?;
                let status = Self::read_status(&tx).await?;
                let limit = status.max_concurrent;
                if !status.admissions_enabled {
                    return Ok((SlotAcquireResult::AdmissionsDisabled, limit, None));
                }
                let expires_at_ms = now.saturating_add(ttl);

                let full = SlotAcquireResult::CapacityFull {
                    active: status.active_slots,
                    max_concurrent: limit,
                };

                // Idempotent renewal if this attempt already holds the same lease_token.
                let existing = tx
                    .execute(
                        "SELECT lease_token FROM ci_lease_slots WHERE attempt_id = ?",
                        Some(vec![param_text(action.attempt_id.as_str())]),
                    )
                    .await?;
                if let Some(row) = existing.rows.first() {
                    let existing_token = text(row, 0)?;
                    if existing_token == action.lease_token {
                        tx.execute(
                            "UPDATE ci_lease_slots SET expires_at_ms = ? WHERE lease_token = ?",
                            Some(vec![
                                param_integer(expires_at_ms),
                                param_text(existing_token),
                            ]),
                        )
                        .await?;
                        return Ok((SlotAcquireResult::Acquired { expires_at_ms }, limit, None));
                    }
                    return Ok((full, limit, None));
                }

                let free = status.max_concurrent.saturating_sub(status.active_slots);
                if !Self::is_next(&tx, &action.repo_id, free, now).await? {
                    return Ok((full, limit, None));
                }

                // Its next build waits behind the repositories that are in line now.
                tx.execute(
                    "DELETE FROM ci_slot_waiters WHERE repo_id = ?",
                    Some(vec![param_text(action.repo_id.as_str())]),
                )
                .await?;
                tx.execute(
                    "INSERT INTO ci_lease_slots
                     (lease_token, repo_id, run_id, attempt_id, acquired_at_ms, expires_at_ms, pool)
                     VALUES (?, ?, ?, ?, ?, ?, ?)",
                    Some(vec![
                        param_text(action.lease_token),
                        param_text(action.repo_id),
                        param_text(action.run_id),
                        param_text(action.attempt_id),
                        param_integer(now),
                        param_integer(expires_at_ms),
                        param_optional_text(action.pool),
                    ]),
                )
                .await?;
                let in_use = status.active_slots.saturating_add(1);
                Ok((
                    SlotAcquireResult::Acquired { expires_at_ms },
                    limit,
                    Some(in_use),
                ))
            })
            .await?;
            // Only now that the grant is saved: a transaction can fail.
            let (result, limit, in_use) = asked;
            tartan_telemetry::metrics().record_ci_slots(limit, in_use);
            Ok(result)
        })
        .await
    }
}

impl Handler<RenewCiSlot> for CiControl {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: RenewCiSlot) -> Result<bool> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "ci_control", RenewCiSlot::NAME, async move {
            let ttl = action.lease_ttl_ms.max(1_000);
            crate::sql::run_tx(ctx.sql(), "renew_ci_slot", move |tx| async move {
                let now = now_ms();
                // Extend this lease before pruning, even if it has expired: while its row is
                // still here no other attempt has taken the slot (acquiring prunes first), so
                // keeping it cannot exceed `max_concurrent`. A ledger that stalled past the
                // expiry keeps its running build; only a lease another attempt has displaced is
                // lost.
                let expires = now.saturating_add(ttl);
                let updated = tx
                    .execute(
                        "UPDATE ci_lease_slots SET expires_at_ms = ? WHERE lease_token = ?",
                        Some(vec![param_integer(expires), param_text(action.lease_token)]),
                    )
                    .await?;
                Self::prune_expired(&tx, now).await?;
                Ok(updated.changes == 1)
            })
            .await
        })
        .await
    }
}

impl Handler<RetainCleanupSlot> for CiControl {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: RetainCleanupSlot) -> Result<()> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "ci_control", RetainCleanupSlot::NAME, async move {
            let slot = action.slot;
            let now = now_ms();
            let expires = now.saturating_add(slot.lease_ttl_ms.max(1_000));
            // Restore a pruned lease even if a new build already took that
            // place. Never evict another holder or change its fence.
            let result = ctx
                .sql()
                .execute(
                    "INSERT INTO ci_lease_slots
                 (lease_token, repo_id, run_id, attempt_id, acquired_at_ms, expires_at_ms, pool)
                 VALUES (?, ?, ?, ?, ?, ?, ?)
                 ON CONFLICT(lease_token) DO UPDATE SET expires_at_ms = excluded.expires_at_ms
                 WHERE ci_lease_slots.repo_id = excluded.repo_id
                   AND ci_lease_slots.run_id = excluded.run_id
                   AND ci_lease_slots.attempt_id = excluded.attempt_id",
                    Some(vec![
                        param_text(slot.lease_token),
                        param_text(slot.repo_id),
                        param_text(slot.run_id),
                        param_text(slot.attempt_id),
                        param_integer(now),
                        param_integer(expires),
                        param_optional_text(slot.pool),
                    ]),
                )
                .await?;
            if result.changes != 1 {
                bail!("cleanup reservation did not match the held lease");
            }
            Ok(())
        })
        .await
    }
}

impl Handler<ReleaseCiSlot> for CiControl {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: ReleaseCiSlot) -> Result<()> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "ci_control", ReleaseCiSlot::NAME, async move {
            ctx.sql()
                .execute(
                    "DELETE FROM ci_lease_slots WHERE lease_token = ?",
                    Some(vec![param_text(action.lease_token)]),
                )
                .await?;
            Ok(())
        })
        .await
    }
}

impl Handler<ListCiSlots> for CiControl {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        _action: ListCiSlots,
    ) -> Result<Vec<CiLeaseSlot>> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "ci_control", ListCiSlots::NAME, async move {
            crate::sql::run_tx(ctx.sql(), "list_ci_slots", |tx| async move {
                Self::prune_expired(&tx, now_ms()).await?;
                let rows = tx
                    .execute(
                        "SELECT lease_token, repo_id, run_id, attempt_id, acquired_at_ms, expires_at_ms, pool
                         FROM ci_lease_slots ORDER BY acquired_at_ms ASC",
                        None,
                    )
                    .await?;
                let mut out = Vec::with_capacity(rows.rows.len());
                for row in &rows.rows {
                    out.push(CiLeaseSlot {
                        lease_token: text(row, 0)?,
                        repo_id: text(row, 1)?,
                        run_id: text(row, 2)?,
                        attempt_id: text(row, 3)?,
                        acquired_at_ms: integer(row, 4)?,
                        expires_at_ms: integer(row, 5)?,
                        pool: optional_text(row, 6)?,
                    });
                }
                Ok(out)
            })
            .await
        })
        .await
    }
}

impl Handler<ReadEvents> for CiControl {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        action: ReadEvents,
    ) -> Result<Vec<crate::Envelope>> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "ci_control", ReadEvents::NAME, async move {
            read(ctx.sql(), &self.source(), action.after, action.limit).await
        })
        .await
    }
}

impl Handler<ReadRecentEvents> for CiControl {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        action: ReadRecentEvents,
    ) -> Result<Vec<crate::Envelope>> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "ci_control", ReadRecentEvents::NAME, async move {
            read_recent(ctx.sql(), &self.source(), action.before, action.limit).await
        })
        .await
    }
}

impl Handler<Flush> for CiControl {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, _action: Flush) -> Result<()> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "ci_control", Flush::NAME, async move {
            self.outbox.flush(&ctx, SubscriberSource::Forge).await
        })
        .await
    }
}

impl Handler<Destroy> for CiControl {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, _action: Destroy) -> Result<()> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(
            caller,
            "ci_control",
            Destroy::NAME,
            async move { ctx.destroy() },
        )
        .await
    }
}
