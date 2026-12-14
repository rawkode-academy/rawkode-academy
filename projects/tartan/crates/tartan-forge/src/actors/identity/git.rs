//! Five-minute Git-only credentials. Each request rechecks the parent without
//! the gateway's PAT cache so rotation, revocation and expiry apply immediately.
use std::sync::Arc;

use anyhow::Result;
use rivetkit::prelude::*;
use tartan_identity_api::{
    Authenticated, CheckGitLease, Credential, GIT_PREFIX, GitLease, IssueGitLease, TokenScope,
};

use super::{
    Identity, MINUTE_MS,
    secrets::{digest_from_hex, random_secret, sha256},
    sessions::authenticate_token,
};
use crate::sql::{integer, now_ms, param_blob, param_integer, param_text, text};

impl Handler<IssueGitLease> for Identity {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        action: IssueGitLease,
    ) -> Result<Option<GitLease>> {
        let secret = format!("{GIT_PREFIX}{}", random_secret()?);
        let now = now_ms();
        // Only a PAT dedicated to this repository may delegate. Its scopes and
        // repository list are immutable. One row per parent also bounds storage.
        let result = ctx
            .sql()
            .execute(
                "INSERT OR REPLACE INTO git_leases(parent,secret_sha256,repo_id,push,expires_at)
             SELECT id, ?, ?, ?, min(expires_at, ?) FROM tokens
             WHERE id = ? AND revoked_at IS NULL AND expires_at > ? AND repos = ?
             RETURNING expires_at",
                Some(vec![
                    param_blob(sha256(&secret)),
                    param_text(action.repo_id),
                    param_integer(i64::from(action.push)),
                    param_integer(now + 5 * MINUTE_MS),
                    param_text(action.parent),
                    param_integer(now),
                    param_text(serde_json::to_string(&[action.path])?),
                ]),
            )
            .await?;
        let Some(row) = result.rows.first() else {
            return Ok(None);
        };
        Ok(Some(GitLease {
            secret,
            expires_at: integer(row, 0)?,
        }))
    }
}

impl Handler<CheckGitLease> for Identity {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        action: CheckGitLease,
    ) -> Result<Option<Authenticated>> {
        let Some(digest) = digest_from_hex(&action.digest) else {
            return Ok(None);
        };
        ctx.sql()
            .transaction(
                move |tx| async move {
                    let now = now_ms();
                    let result = tx
                        .execute(
                            "SELECT hex(t.secret_sha256), g.push FROM git_leases g
                     JOIN tokens t ON t.id = g.parent
                     WHERE g.secret_sha256 = ? AND g.repo_id = ? AND g.expires_at > ?",
                            Some(vec![
                                param_blob(digest),
                                param_text(action.repo_id),
                                param_integer(now),
                            ]),
                        )
                        .await?;
                    let Some(row) = result.rows.first() else {
                        return Ok(None);
                    };
                    let mut parent =
                        authenticate_token(&tx, hex::decode(text(row, 0)?)?, now).await?;
                    if let Some(Authenticated {
                        credential: Credential::Token { scopes, .. },
                        ..
                    }) = &mut parent
                    {
                        let push = integer(row, 1)? == 1;
                        scopes.retain(|scope| {
                            *scope == TokenScope::Read || (push && *scope == TokenScope::Write)
                        });
                    }
                    Ok(parent)
                },
                SqliteTransactionOptions {
                    name: Some("check_git_lease"),
                    timeout: None,
                },
            )
            .await
    }
}
