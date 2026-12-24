//! Durable MCP webhooks. The gateway owns the protocol, including encryption and network I/O.
//! Only the identity actor can bind a subscription to a live connector session. A lease fences
//! workers on different gateways. Neither polling for work nor sending it extends a session.

use std::sync::Arc;

use anyhow::Result;
use rivetkit::prelude::*;
use serde::{Deserialize, Serialize};
use tartan_identity_api::{Authenticated, Credential, SessionKind};

use super::{Identity, accounts::credential_facts};
use crate::actors::{CallerSpan, trace_actor_rpc};
use crate::sql::{integer, now_ms, optional_integer, param_integer, param_text, run_tx, text};

pub(super) const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS mcp_webhooks (
        id TEXT PRIMARY KEY,
        account TEXT NOT NULL,
        session_id TEXT NOT NULL,
        callback_hash TEXT NOT NULL,
        verified_at INTEGER NOT NULL,
        expires_at INTEGER NOT NULL,
        source TEXT NOT NULL,
        sealed TEXT NOT NULL,
        revision TEXT NOT NULL,
        after_seq INTEGER NOT NULL,
        failures INTEGER NOT NULL DEFAULT 0,
        next_at INTEGER NOT NULL,
        lease TEXT
    );
    CREATE INDEX IF NOT EXISTS mcp_webhooks_due ON mcp_webhooks (next_at);
    CREATE INDEX IF NOT EXISTS mcp_webhooks_account ON mcp_webhooks (account, callback_hash);
    CREATE INDEX IF NOT EXISTS mcp_webhooks_expiry ON mcp_webhooks (expires_at);
";

const MAX_PER_ACCOUNT: i64 = 64;
const MAX_SUBSCRIPTIONS: i64 = 4096;
const LEASE_MS: i64 = 60_000;

/// Look up a subscription and the last verification of this account's callback.
#[derive(Clone, Serialize, Deserialize)]
pub struct Lookup {
    /// Deterministic subscription ID.
    pub id: String,
    /// The authenticated account.
    pub account: String,
    /// Digest of the normalized callback URL.
    pub callback_hash: String,
}

/// The current configuration, if any, plus the verification shared by this account's subscriptions.
#[derive(Clone, Serialize, Deserialize)]
pub struct Found {
    /// Only a subscription that has not expired.
    pub current: Option<Current>,
    /// Original verification time, never extended by a cache hit.
    pub verified_at: Option<i64>,
}

/// Enough to refresh a subscription without overwriting concurrent changes.
#[derive(Clone, Serialize, Deserialize)]
pub struct Current {
    /// Changes on refresh, but not on delivery.
    pub revision: String,
    /// Encrypted subscription settings.
    pub sealed: String,
    /// Immutable source, including the installation ID for extension events.
    pub source: String,
}

impl Action for Lookup {
    type Output = Found;
    const NAME: &'static str = "lookupMcpWebhook";
}

impl Handler<Lookup> for Identity {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: Lookup) -> Result<Found> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "identity", Lookup::NAME, async move {
            let result = ctx.sql().query(
                "SELECT MAX(verified_at), MAX(CASE WHEN id = ?1 THEN revision END),
                        MAX(CASE WHEN id = ?1 THEN sealed END), MAX(CASE WHEN id = ?1 THEN source END)
                 FROM mcp_webhooks WHERE account = ?2 AND callback_hash = ?3 AND expires_at > ?4",
                Some(vec![param_text(action.id), param_text(action.account),
                    param_text(action.callback_hash), param_integer(now_ms())]),
            ).await?;
            let row = &result.rows[0];
            let current = match crate::sql::optional_text(row, 1)? {
                Some(revision) => Some(Current {
                    revision, sealed: text(row, 2)?, source: text(row, 3)?,
                }),
                None => None,
            };
            Ok(Found { current, verified_at: optional_integer(row, 0)? })
        }).await
    }
}

/// Install a verified subscription or refresh the version returned by [`Lookup`].
#[derive(Clone, Serialize, Deserialize)]
pub struct Subscribe {
    /// Subscription identity and account.
    pub key: Lookup,
    /// The connector session that authorized this request, never its bearer secret.
    pub session_id: String,
    /// Expected version, or none when creating.
    pub expected: Option<String>,
    /// The last successful verification, in milliseconds.
    pub verified_at: i64,
    /// Absolute expiry, in milliseconds.
    pub expires_at: i64,
    /// Source resolved from the repository and installation, not supplied by the client.
    pub source: String,
    /// Encrypted callback, keys, scope and filters.
    pub sealed: String,
    /// Start after this sequence. Ignored on refresh.
    pub after: u64,
}

/// Result of atomically granting a subscription.
#[derive(Clone, Serialize, Deserialize, Debug, Eq, PartialEq)]
pub enum Granted {
    /// The actual durable cursor, including any concurrent acknowledgements.
    Saved(u64),
    /// Another request changed the subscription.
    Changed,
    /// The connector has been revoked or expired.
    Denied,
    /// The owner or the forge has reached its limit.
    Full,
}

impl Action for Subscribe {
    type Output = Granted;
    const NAME: &'static str = "subscribeMcpWebhook";
}

impl Handler<Subscribe> for Identity {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, sub: Subscribe) -> Result<Granted> {
        trace_actor_rpc(
            CallerSpan::of(&ctx),
            "identity",
            Subscribe::NAME,
            run_tx(ctx.sql(), "subscribe_mcp", move |tx| save(tx, sub)),
        )
        .await
    }
}

async fn save(tx: rivetkit::SqliteTransaction, sub: Subscribe) -> Result<Granted> {
    let now = now_ms();
    let Lookup {
        id,
        account,
        callback_hash,
    } = sub.key;
    let session = tx.execute(
        "SELECT 1 FROM sessions WHERE id = ? AND account = ? AND kind = 'mcp' AND expires_at > ?",
        Some(vec![param_text(&sub.session_id), param_text(&account), param_integer(now)]),
    ).await?;
    if sub.expires_at <= now || session.rows.is_empty() {
        return Ok(Granted::Denied);
    }
    tx.execute(
        "DELETE FROM mcp_webhooks WHERE expires_at <= ?",
        Some(vec![param_integer(now)]),
    )
    .await?;
    let existing = tx
        .execute(
            "SELECT revision, source, after_seq FROM mcp_webhooks WHERE id = ? AND account = ?",
            Some(vec![param_text(&id), param_text(&account)]),
        )
        .await?;
    let after = if let Some(row) = existing.rows.first() {
        if sub.expected.as_deref() != Some(text(row, 0)?.as_str()) || sub.source != text(row, 1)? {
            return Ok(Granted::Changed);
        }
        integer(row, 2)?
    } else {
        if sub.expected.is_some() {
            return Ok(Granted::Changed);
        }
        let counts = tx
            .execute(
                "SELECT COUNT(*), COUNT(*) FILTER (WHERE account = ?) FROM mcp_webhooks",
                Some(vec![param_text(&account)]),
            )
            .await?;
        if integer(&counts.rows[0], 0)? >= MAX_SUBSCRIPTIONS
            || integer(&counts.rows[0], 1)? >= MAX_PER_ACCOUNT
        {
            return Ok(Granted::Full);
        }
        i64::try_from(sub.after)?
    };
    // A refresh preserves the cursor, retry budget and any in-flight lease. An already
    // delivered event can still be acknowledged. Check fences an old worker before a POST.
    tx.execute(
        "INSERT INTO mcp_webhooks
         (id, account, session_id, callback_hash, verified_at, expires_at, source, sealed,
          revision, after_seq, next_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT(id) DO UPDATE SET
            session_id = excluded.session_id, verified_at = excluded.verified_at,
            expires_at = excluded.expires_at, sealed = excluded.sealed,
            revision = excluded.revision
         WHERE account = excluded.account",
        Some(vec![
            param_text(id),
            param_text(account),
            param_text(sub.session_id),
            param_text(callback_hash),
            param_integer(sub.verified_at),
            param_integer(sub.expires_at),
            param_text(sub.source),
            param_text(sub.sealed),
            param_text(ulid::Ulid::new().to_string()),
            param_integer(after),
            param_integer(now),
        ]),
    )
    .await?;
    Ok(Granted::Saved(u64::try_from(after)?))
}

/// Idempotently remove the authenticated account's subscription, including any outstanding lease.
#[derive(Clone, Serialize, Deserialize)]
pub struct Unsubscribe {
    /// Deterministic subscription ID.
    pub id: String,
    /// The authenticated account.
    pub account: String,
}

impl Action for Unsubscribe {
    type Output = ();
    const NAME: &'static str = "unsubscribeMcpWebhook";
}

impl Handler<Unsubscribe> for Identity {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: Unsubscribe) -> Result<()> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "identity", Unsubscribe::NAME, async move {
            ctx.sql()
                .execute(
                    "DELETE FROM mcp_webhooks WHERE id = ? AND account = ?",
                    Some(vec![param_text(action.id), param_text(action.account)]),
                )
                .await?;
            Ok(())
        })
        .await
    }
}

/// Take the next due subscription. If the gateway dies the lease lapses and its cursor stays.
#[derive(Clone, Serialize, Deserialize)]
pub struct Claim {}

/// One worker's right to act on a particular subscription.
#[derive(Clone, Serialize, Deserialize)]
pub struct Lease {
    /// Deterministic subscription ID.
    pub id: String,
    /// Unique to this claim.
    pub token: String,
    /// The version of the sealed destination that the worker read.
    pub revision: String,
}

/// A leased subscription, never the plaintext callback or signing key.
#[derive(Clone, Serialize, Deserialize)]
pub struct Delivery {
    /// Identifies this attempt.
    pub lease: Lease,
    /// Encrypted settings.
    pub sealed: String,
    /// Original event source.
    pub source: String,
    /// Last processed sequence.
    pub after: u64,
    /// Previous attempts on the next event.
    pub failures: u32,
    /// Absolute expiration in milliseconds.
    pub expires_at: i64,
}

impl Action for Claim {
    type Output = Option<Delivery>;
    const NAME: &'static str = "claimMcpWebhook";
}

impl Handler<Claim> for Identity {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, _: Claim) -> Result<Option<Delivery>> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "identity", Claim::NAME, async move {
            let now = now_ms();
            let token = ulid::Ulid::new().to_string();
            let result = ctx
                .sql()
                .execute(
                    "UPDATE mcp_webhooks SET lease = ?1, next_at = ?2
                 WHERE id = (SELECT id FROM mcp_webhooks
                     WHERE next_at <= ?3 AND expires_at > ?3 ORDER BY next_at, rowid LIMIT 1)
                 RETURNING id, sealed, source, after_seq, failures, expires_at, revision",
                    Some(vec![
                        param_text(&token),
                        param_integer(now + LEASE_MS),
                        param_integer(now),
                    ]),
                )
                .await?;
            result
                .rows
                .first()
                .map(|row| {
                    Ok(Delivery {
                        lease: Lease {
                            id: text(row, 0)?,
                            token,
                            revision: text(row, 6)?,
                        },
                        sealed: text(row, 1)?,
                        source: text(row, 2)?,
                        after: u64::try_from(integer(row, 3)?)?,
                        failures: u32::try_from(integer(row, 4)?)?,
                        expires_at: integer(row, 5)?,
                    })
                })
                .transpose()
        })
        .await
    }
}

/// Check the lease and the original connector without sliding its expiry.
#[derive(Clone, Serialize, Deserialize)]
pub struct Check(pub Lease);

impl Action for Check {
    type Output = Option<Authenticated>;
    const NAME: &'static str = "checkMcpWebhook";
}

impl Handler<Check> for Identity {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        action: Check,
    ) -> Result<Option<Authenticated>> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "identity", Check::NAME, async move {
            run_tx(ctx.sql(), "check_mcp_webhook", move |tx| async move {
                let result = tx
                    .execute(
                        "SELECT s.id, s.account, s.mcp_write FROM mcp_webhooks w
                     JOIN sessions s ON s.id = w.session_id AND s.account = w.account
                     WHERE w.id = ?1 AND w.lease = ?2 AND w.next_at > ?3 AND w.expires_at > ?3
                       AND s.kind = 'mcp' AND s.expires_at > ?3 AND w.revision = ?4",
                        Some(vec![
                            param_text(action.0.id),
                            param_text(action.0.token),
                            param_integer(now_ms()),
                            param_text(action.0.revision),
                        ]),
                    )
                    .await?;
                let Some(row) = result.rows.first() else {
                    return Ok(None);
                };
                let account = text(row, 1)?;
                let Some(facts) = credential_facts(&tx, &account).await? else {
                    return Ok(None);
                };
                Ok(Some(Authenticated {
                    account,
                    name: facts.name,
                    did: facts.did,
                    references: facts.references,
                    credential: Credential::Session {
                        id: text(row, 0)?,
                        kind: SessionKind::Mcp,
                        mcp_write: integer(row, 2)? != 0,
                    },
                }))
            })
            .await
        })
        .await
    }
}

/// What to do with a leased subscription after one delivery or bounded read.
#[derive(Clone, Serialize, Deserialize)]
pub struct Finish {
    /// Only the current lease can update the row.
    pub lease: Lease,
    /// New progress. None permanently stops this subscription.
    pub progress: Option<Progress>,
}

/// Where and when a worker should resume.
#[derive(Clone, Serialize, Deserialize)]
pub struct Progress {
    /// Last safely processed sequence.
    pub after: u64,
    /// Retry count for the next event.
    pub failures: u32,
    /// Delay until the next claim in milliseconds.
    pub delay_ms: u32,
}

impl Action for Finish {
    type Output = ();
    const NAME: &'static str = "finishMcpWebhook";
}

impl Handler<Finish> for Identity {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: Finish) -> Result<()> {
        trace_actor_rpc(
            CallerSpan::of(&ctx),
            "identity",
            Finish::NAME,
            finish(ctx.sql(), action),
        )
        .await
    }
}

async fn finish(db: &rivetkit::SqliteDb, action: Finish) -> Result<()> {
    let Lease {
        id,
        token,
        revision,
    } = action.lease;
    if let Some(progress) = action.progress {
        db.execute(
            "UPDATE mcp_webhooks SET after_seq = ?1, failures = ?2, next_at = ?3, lease = NULL
             WHERE id = ?4 AND lease = ?5 AND after_seq <= ?1",
            Some(vec![
                param_integer(i64::try_from(progress.after)?),
                param_integer(i64::from(progress.failures)),
                param_integer(now_ms() + i64::from(progress.delay_ms)),
                param_text(id),
                param_text(token),
            ]),
        )
        .await?;
    } else {
        // A refresh may have replaced the credential or key since the claim. In that case
        // release the lease instead of letting the old worker remove the new subscription.
        let deleted = db
            .execute(
                "DELETE FROM mcp_webhooks WHERE id = ? AND lease = ? AND revision = ?",
                Some(vec![
                    param_text(&id),
                    param_text(&token),
                    param_text(revision),
                ]),
            )
            .await?;
        if deleted.changes == 0 {
            db.execute(
                "UPDATE mcp_webhooks SET lease = NULL, next_at = ? WHERE id = ? AND lease = ?",
                Some(vec![
                    param_integer(now_ms()),
                    param_text(id),
                    param_text(token),
                ]),
            )
            .await?;
        }
    }
    Ok(())
}
