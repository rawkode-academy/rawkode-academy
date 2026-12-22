//! Browser and CLI sessions (design D6) and authenticating credentials (design D4).

use std::sync::Arc;

use anyhow::{Result, bail};
use rivetkit::SqliteTransaction;
use rivetkit::prelude::*;
use tartan_identity_api::{
    Authenticate, Authenticated, CLI_SESSION_PREFIX, CreateMcpSession, CreateSession, Credential,
    CredentialKind, EndSession, ListSessions, MAX_DEVICE_CHARS, MCP_SESSION_PREFIX, NewSession,
    SessionInfo, SessionKind, TokenScope,
};

use super::accounts::credential_facts;
use super::secrets::{digest_from_hex, random_secret, sha256};
use super::{DAY_MS, HOUR_MS, Identity, is_display_text, require_account};
use crate::actors::{CallerSpan, trace_actor_rpc};
use crate::sql::{
    integer, now_ms, optional_integer, optional_text, param_blob, param_integer,
    param_optional_text, param_text, text,
};

/// A session ends this long after it was created.
pub(super) const SESSION_LIFETIME_MS: i64 = 30 * DAY_MS;
/// A session ends after this long without use.
pub(super) const SESSION_IDLE_MS: i64 = 7 * DAY_MS;
/// An MCP session ends this long after it was last used: each use, recorded at most once an
/// hour, moves its expiry this far ahead, so a connector in use stays connected.
const MCP_SESSION_LIFETIME_MS: i64 = 30 * DAY_MS;
/// `last_used_at` is written at most this often per credential.
const LAST_USED_EVERY_MS: i64 = HOUR_MS;
/// The longest browser user agent kept.
const MAX_USER_AGENT_CHARS: usize = 256;
/// Maximum sessions returned by [`ListSessions`].
const LIST_SESSIONS_LIMIT: i64 = 500;

fn kind_from_str(kind: &str) -> Option<SessionKind> {
    match kind {
        "browser" => Some(SessionKind::Browser),
        "cli" => Some(SessionKind::Cli),
        "mcp" => Some(SessionKind::Mcp),
        _ => None,
    }
}

/// The device text stored for a session: a CLI device name as validated, or a browser's user
/// agent with control characters removed and cut to [`MAX_USER_AGENT_CHARS`].
fn device_text(kind: SessionKind, device: Option<String>) -> Result<Option<String>> {
    let Some(device) = device else {
        return Ok(None);
    };
    match kind {
        SessionKind::Cli | SessionKind::Mcp => {
            if !is_display_text(&device, MAX_DEVICE_CHARS) {
                bail!("a device name is 1 to {MAX_DEVICE_CHARS} printable characters");
            }
            Ok(Some(device))
        }
        SessionKind::Browser => Ok(Some(
            device
                .chars()
                .filter(|c| !c.is_control())
                .take(MAX_USER_AGENT_CHARS)
                .collect(),
        )),
    }
}

/// Inserts a session for `account` in `tx` and answers it with its secret.
pub(super) async fn insert_session(
    tx: &SqliteTransaction,
    account: &str,
    kind: SessionKind,
    device: Option<String>,
    now: i64,
) -> Result<NewSession> {
    let secret = match kind {
        SessionKind::Browser => random_secret()?,
        SessionKind::Cli => format!("{CLI_SESSION_PREFIX}{}", random_secret()?),
        SessionKind::Mcp => format!("{MCP_SESSION_PREFIX}{}", random_secret()?),
    };
    let id = ulid::Ulid::new().to_string();
    let expires_at = now
        + match kind {
            SessionKind::Mcp => MCP_SESSION_LIFETIME_MS,
            SessionKind::Browser | SessionKind::Cli => SESSION_LIFETIME_MS,
        };
    tx.execute(
        "INSERT INTO sessions
         (id, secret_sha256, account, kind, device, created_at, expires_at, last_used_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
        Some(vec![
            param_text(id.as_str()),
            param_blob(sha256(&secret)),
            param_text(account),
            param_text(kind.as_str()),
            param_optional_text(device),
            param_integer(now),
            param_integer(expires_at),
            param_integer(now),
        ]),
    )
    .await?;
    Ok(NewSession {
        id,
        account: account.to_owned(),
        secret,
        expires_at,
    })
}

/// The live browser or CLI session `id`, as `(account, kind)`. An MCP session never counts.
pub(super) async fn live_session(
    tx: &SqliteTransaction,
    id: &str,
    now: i64,
) -> Result<Option<(String, SessionKind)>> {
    let result = tx
        .execute(
            "SELECT account, kind FROM sessions
             WHERE id = ? AND kind != 'mcp' AND expires_at > ? AND last_used_at > ?",
            Some(vec![
                param_text(id),
                param_integer(now),
                param_integer(now - SESSION_IDLE_MS),
            ]),
        )
        .await?;
    let Some(row) = result.rows.first() else {
        return Ok(None);
    };
    let account = text(row, 0)?;
    Ok(kind_from_str(&text(row, 1)?).map(|kind| (account, kind)))
}

impl Handler<CreateSession> for Identity {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: CreateSession) -> Result<NewSession> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "identity", CreateSession::NAME, async move {
            require_account(&action.account)?;
            let device = device_text(action.kind, action.device)?;
            let now = now_ms();
            crate::sql::run_tx(ctx.sql(), "create_session", move |tx| async move {
                insert_session(&tx, &action.account, action.kind, device, now).await
            })
            .await
        })
        .await
    }
}

impl Handler<CreateMcpSession> for Identity {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        action: CreateMcpSession,
    ) -> Result<NewSession> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "identity", CreateMcpSession::NAME, async move {
            require_account(&action.account)?;
            let device = device_text(SessionKind::Mcp, action.device)?;
            let now = now_ms();
            crate::sql::run_tx(ctx.sql(), "create_mcp_session", move |tx| async move {
                let session =
                    insert_session(&tx, &action.account, SessionKind::Mcp, device, now).await?;
                tx.execute(
                    "UPDATE sessions SET mcp_write = ? WHERE id = ?",
                    Some(vec![
                        param_integer(i64::from(action.write)),
                        param_text(session.id.as_str()),
                    ]),
                )
                .await?;
                Ok(session)
            })
            .await
        })
        .await
    }
}

impl Handler<Authenticate> for Identity {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        action: Authenticate,
    ) -> Result<Option<Authenticated>> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "identity", Authenticate::NAME, async move {
            let kind = match action.kind {
                CredentialKind::BrowserSession => "browser_session",
                CredentialKind::CliSession => "cli_session",
                CredentialKind::McpSession => "mcp_session",
                CredentialKind::Token => "token",
            };
            let Some(digest) = digest_from_hex(&action.secret_sha256) else {
                tartan_telemetry::metrics().record_identity_auth(kind, "denied");
                return Ok(None);
            };
            let now = now_ms();
            let result = crate::sql::run_tx(ctx.sql(), "authenticate", move |tx| async move {
                match action.kind {
                    CredentialKind::BrowserSession => {
                        authenticate_session(&tx, digest, SessionKind::Browser, now).await
                    }
                    CredentialKind::CliSession => {
                        authenticate_session(&tx, digest, SessionKind::Cli, now).await
                    }
                    CredentialKind::McpSession => {
                        authenticate_session(&tx, digest, SessionKind::Mcp, now).await
                    }
                    CredentialKind::Token => authenticate_token(&tx, digest, now).await,
                }
            })
            .await;
            let outcome = match &result {
                Ok(Some(_)) => "ok",
                Ok(None) => "denied",
                Err(_) => "error",
            };
            tartan_telemetry::metrics().record_identity_auth(kind, outcome);
            result
        })
        .await
    }
}

async fn authenticate_session(
    tx: &SqliteTransaction,
    digest: Vec<u8>,
    expected: SessionKind,
    now: i64,
) -> Result<Option<Authenticated>> {
    let result = tx
        .execute(
            "SELECT id, account, kind, expires_at, last_used_at, mcp_write FROM sessions
             WHERE secret_sha256 = ?",
            Some(vec![param_blob(digest)]),
        )
        .await?;
    let Some(row) = result.rows.first() else {
        return Ok(None);
    };
    let (id, account) = (text(row, 0)?, text(row, 1)?);
    let kind = kind_from_str(&text(row, 2)?);
    let (expires_at, last_used_at) = (integer(row, 3)?, integer(row, 4)?);
    let mcp = expected == SessionKind::Mcp;
    // A cookie value presented as a bearer secret, or the reverse, is refused. An MCP session
    // has no idle limit: its expiry slides instead.
    if kind != Some(expected)
        || expires_at <= now
        || (!mcp && last_used_at <= now - SESSION_IDLE_MS)
    {
        return Ok(None);
    }
    if now - last_used_at >= LAST_USED_EVERY_MS {
        if mcp {
            tx.execute(
                "UPDATE sessions SET last_used_at = ?, expires_at = ? WHERE id = ?",
                Some(vec![
                    param_integer(now),
                    param_integer(now + MCP_SESSION_LIFETIME_MS),
                    param_text(id.as_str()),
                ]),
            )
            .await?;
        } else {
            tx.execute(
                "UPDATE sessions SET last_used_at = ? WHERE id = ?",
                Some(vec![param_integer(now), param_text(id.as_str())]),
            )
            .await?;
        }
    }
    let mcp_write = mcp && integer(row, 5)? != 0;
    let Some(facts) = credential_facts(tx, &account).await? else {
        return Ok(None);
    };
    Ok(Some(Authenticated {
        account,
        name: facts.name,
        did: facts.did,
        references: facts.references,
        credential: Credential::Session {
            id,
            kind: expected,
            mcp_write,
        },
    }))
}

async fn authenticate_token(
    tx: &SqliteTransaction,
    digest: Vec<u8>,
    now: i64,
) -> Result<Option<Authenticated>> {
    let result = tx
        .execute(
            "SELECT id, account, scopes, repos, expires_at, last_used_at, revoked_at, tool_grant FROM tokens
             WHERE secret_sha256 = ?",
            Some(vec![param_blob(digest)]),
        )
        .await?;
    let Some(row) = result.rows.first() else {
        return Ok(None);
    };
    let (id, account) = (text(row, 0)?, text(row, 1)?);
    let scopes: Vec<TokenScope> = serde_json::from_str(&text(row, 2)?)?;
    let repos: Option<Vec<String>> = optional_text(row, 3)?
        .map(|repos| serde_json::from_str(&repos))
        .transpose()?;
    let expires_at = integer(row, 4)?;
    let last_used_at = optional_integer(row, 5)?;
    if optional_integer(row, 6)?.is_some() || expires_at <= now {
        return Ok(None);
    }
    if last_used_at.is_none_or(|used| now - used >= LAST_USED_EVERY_MS) {
        tx.execute(
            "UPDATE tokens SET last_used_at = ? WHERE id = ?",
            Some(vec![param_integer(now), param_text(id.as_str())]),
        )
        .await?;
    }
    let Some(facts) = credential_facts(tx, &account).await? else {
        return Ok(None);
    };
    Ok(Some(Authenticated {
        account,
        name: facts.name,
        did: facts.did,
        references: facts.references,
        credential: Credential::Token {
            id,
            scopes,
            repos,
            tool_grant: optional_text(row, 7)?
                .map(|grant| serde_json::from_str(&grant))
                .transpose()?,
        },
    }))
}

impl Handler<ListSessions> for Identity {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        action: ListSessions,
    ) -> Result<Vec<SessionInfo>> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "identity", ListSessions::NAME, async move {
            let now = now_ms();
            let result = ctx
                .sql()
                .query(
                    "SELECT id, kind, device, created_at, last_used_at, expires_at FROM sessions
                     WHERE account = ? AND expires_at > ? AND (kind = 'mcp' OR last_used_at > ?)
                     ORDER BY created_at DESC, id DESC LIMIT ?",
                    Some(vec![
                        param_text(action.account.as_str()),
                        param_integer(now),
                        param_integer(now - SESSION_IDLE_MS),
                        param_integer(LIST_SESSIONS_LIMIT),
                    ]),
                )
                .await?;
            result
                .rows
                .iter()
                .filter_map(|row| {
                    let kind = kind_from_str(&text(row, 1).ok()?)?;
                    Some(Ok(SessionInfo {
                        id: text(row, 0).ok()?,
                        kind,
                        device: optional_text(row, 2).ok()?,
                        created_at: integer(row, 3).ok()?,
                        last_used_at: integer(row, 4).ok()?,
                        expires_at: integer(row, 5).ok()?,
                    }))
                })
                .collect()
        })
        .await
    }
}

impl Handler<EndSession> for Identity {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: EndSession) -> Result<bool> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "identity", EndSession::NAME, async move {
            Ok(ctx
                .sql()
                .execute(
                    "DELETE FROM sessions WHERE id = ? AND account = ?",
                    Some(vec![
                        param_text(action.id.as_str()),
                        param_text(action.account.as_str()),
                    ]),
                )
                .await?
                .changes
                > 0)
        })
        .await
    }
}
