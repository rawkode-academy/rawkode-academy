//! Access tokens (design D5): created from a session or by the operator for an owner, stored
//! by the SHA-256 of their secret, revocable by their DID or any owner.

use std::collections::BTreeSet;
use std::sync::Arc;

use anyhow::Result;
use rivetkit::prelude::*;
use rivetkit::{ColumnValue, SqliteTransaction};
use serde_json::json;
use tartan_identity_api::{
    AdminCreateToken, AdminListTokens, AdminRevokeToken, CreateToken, ListTokens, MAX_TOKEN_DAYS,
    MAX_TOKEN_NAME_CHARS, MAX_TOKENS_PER_DID, NewToken, RevokeToken, TOKEN_PREFIX, TokenInfo,
    TokenRefusal, TokenRequest, TokenScope, ToolGrant,
};

use super::accounts::{account_for_owner, credential_facts};
use super::secrets::{random_secret, sha256};
use super::sessions::live_session;
use super::{DAY_MS, Identity, SOURCE, is_display_text};
use crate::NodeKind;
use crate::actors::forge::moves::Moved;
use crate::actors::{CallerSpan, trace_actor_rpc};
use crate::event_log::append;
use crate::services::services;
use crate::sql::{
    integer, now_ms, optional_integer, optional_text, param_blob, param_integer,
    param_optional_text, param_text, text,
};

/// The most repository entries one token may list.
const MAX_REPOS: usize = 100;
/// Maximum tokens returned by [`ListTokens`] / [`AdminListTokens`].
const LIST_TOKENS_LIMIT: i64 = 500;

/// Who revoked a token through the operator path.
const OPERATOR: &str = "operator";

/// A token request after validation.
struct Validated {
    name: String,
    scopes: Vec<TokenScope>,
    repos: Option<Vec<String>>,
    tool_grant: Option<ToolGrant>,
    lifetime_ms: i64,
}

fn invalid(message: impl Into<String>) -> TokenRefusal {
    TokenRefusal::Invalid {
        message: message.into(),
    }
}

/// Checks a token request: a printable name, a non-empty set of distinct scopes, distinct
/// `org/repo` or `org/*` entries, and an expiry of 1 to 365 days.
fn validate(request: TokenRequest) -> Result<Validated, TokenRefusal> {
    let name = request.name.trim().to_owned();
    if !is_display_text(&name, MAX_TOKEN_NAME_CHARS) {
        return Err(invalid(format!(
            "a token name is 1 to {MAX_TOKEN_NAME_CHARS} printable characters"
        )));
    }
    if request.scopes.is_empty() {
        return Err(invalid("a token needs at least one scope"));
    }
    let scopes: BTreeSet<TokenScope> = request.scopes.iter().copied().collect();
    if scopes.len() != request.scopes.len() {
        return Err(invalid("a scope is listed twice"));
    }
    let repos = match request.repos {
        None => None,
        Some(repos) => {
            if repos.is_empty() || repos.len() > MAX_REPOS {
                return Err(invalid(format!(
                    "repos lists 1 to {MAX_REPOS} entries, or is left out"
                )));
            }
            let mut seen = BTreeSet::new();
            for entry in &repos {
                if !valid_repo_entry(entry) {
                    return Err(invalid(format!(
                        "{entry:?} is not org/repo or org/* with valid slugs"
                    )));
                }
                if !seen.insert(entry.as_str()) {
                    return Err(invalid(format!("{entry:?} is listed twice")));
                }
            }
            Some(repos)
        }
    };
    if let Some(grant) = &request.tool_grant {
        // Store ordinary read scope. Readers of the old schema cannot accidentally
        // interpret a limited grant as permission to push or call every write tool.
        if request.scopes != [TokenScope::Read]
            || !matches!(repos.as_deref(), Some([repo]) if !repo.ends_with("/*"))
        {
            return Err(invalid(
                "a tool grant needs only read scope and one exact repository",
            ));
        }
        let part = |s: &str| {
            !matches!(s, "" | "." | "..")
                && s.len() <= 256
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        };
        if (!grant.project.is_empty() && !tartan_config::valid_project_name(&grant.project))
            || !part(&grant.extension)
            || !part(&grant.tool)
            || !grant
                .pin
                .split_once('.')
                .is_some_and(|(id, digest)| part(id) && part(digest))
        {
            return Err(invalid(
                "invalid project, extension, tool or installation pin",
            ));
        }
    }
    if !(1..=MAX_TOKEN_DAYS).contains(&request.expires_in_days) {
        return Err(invalid(format!(
            "expires_in_days is 1 to {MAX_TOKEN_DAYS}, not {}",
            request.expires_in_days
        )));
    }
    Ok(Validated {
        name,
        scopes: scopes.into_iter().collect(),
        repos,
        tool_grant: request.tool_grant,
        lifetime_ms: i64::from(request.expires_in_days) * DAY_MS,
    })
}

/// Whether `entry` is a repository path (`acme/platform/api`, or a top-level `notes`) or a
/// group prefix (`acme/platform/*`, at any depth); `org/repo` and `org/*` entries from before
/// groups have the same form.
fn valid_repo_entry(entry: &str) -> bool {
    let path = entry.strip_suffix("/*").unwrap_or(entry);
    path.parse::<crate::NodePath>().is_ok()
}

/// Has the tokens that are limited to a group or repository follow it to its new address, so they
/// neither lose it nor reach what is created at the old one. Repeating it changes nothing.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct MoveTokens {
    /// The move.
    pub move_id: String,
    /// What moved, and where to.
    pub moved: Moved,
}

impl Action for MoveTokens {
    type Output = ();

    const NAME: &'static str = "moveTokens";
}

/// A token's list after a move, or `None` when it names nothing that moved.
fn moved_entries(entries: &[String], moved: &Moved) -> Option<Vec<String>> {
    let follow = |entry: &String| match entry.strip_suffix("/*") {
        // Below a repository there is nothing to list.
        Some(_) if moved.kind == NodeKind::Repo => None,
        Some(group) => moved.follow(group).map(|group| format!("{group}/*")),
        None => moved.follow(entry),
    };
    let mut changed = false;
    let mut seen = BTreeSet::new();
    let mut list = Vec::with_capacity(entries.len());
    for entry in entries {
        let next = follow(entry);
        changed |= next.is_some();
        let next = next.unwrap_or_else(|| entry.clone());
        if seen.insert(next.clone()) {
            list.push(next);
        }
    }
    changed.then_some(list)
}

impl Handler<MoveTokens> for Identity {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: MoveTokens) -> Result<()> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "identity", MoveTokens::NAME, async move {
            crate::sql::run_tx(ctx.sql(), "move_tokens", move |tx| async move {
                let first = tx
                    .execute(
                        "INSERT OR IGNORE INTO token_moves (move_id) VALUES (?)",
                        Some(vec![param_text(action.move_id)]),
                    )
                    .await?;
                if first.changes == 0 {
                    return Ok(());
                }
                let limited = tx
                    .execute("SELECT id, repos FROM tokens WHERE repos IS NOT NULL", None)
                    .await?;
                for row in &limited.rows {
                    let entries: Vec<String> = serde_json::from_str(&text(row, 1)?)?;
                    let Some(entries) = moved_entries(&entries, &action.moved) else {
                        continue;
                    };
                    tx.execute(
                        "UPDATE tokens SET repos = ? WHERE id = ?",
                        Some(vec![
                            param_text(serde_json::to_string(&entries)?),
                            param_text(text(row, 0)?),
                        ]),
                    )
                    .await?;
                }
                Ok(())
            })
            .await
        })
        .await
    }
}

const TOKEN_COLUMNS: &str = "id, account, name, scopes, repos, created_at, expires_at, last_used_at, \
     revoked_at, revoked_by, tool_grant";

fn token_from_row(row: &[ColumnValue]) -> Result<TokenInfo> {
    Ok(TokenInfo {
        id: text(row, 0)?,
        account: text(row, 1)?,
        name: text(row, 2)?,
        scopes: serde_json::from_str(&text(row, 3)?)?,
        repos: optional_text(row, 4)?
            .map(|repos| serde_json::from_str(&repos))
            .transpose()?,
        created_at: integer(row, 5)?,
        expires_at: integer(row, 6)?,
        last_used_at: optional_integer(row, 7)?,
        revoked_at: optional_integer(row, 8)?,
        revoked_by: optional_text(row, 9)?,
        tool_grant: optional_text(row, 10)?
            .map(|grant| serde_json::from_str(&grant))
            .transpose()?,
    })
}

/// Creates a token for `account` in `tx`, within the per-account cap, recording
/// `token.created` without the secret.
async fn insert_token(
    tx: &SqliteTransaction,
    account: &str,
    request: Validated,
    now: i64,
) -> Result<Result<NewToken, TokenRefusal>> {
    let live = tx
        .execute(
            "SELECT COUNT(*) FROM tokens WHERE account = ? AND revoked_at IS NULL AND expires_at > ?",
            Some(vec![param_text(account), param_integer(now)]),
        )
        .await?;
    let count = live.rows.first().map_or(Ok(0), |row| integer(row, 0))?;
    if usize::try_from(count).unwrap_or(usize::MAX) >= MAX_TOKENS_PER_DID {
        return Ok(Err(TokenRefusal::TooMany));
    }
    let secret = format!("{TOKEN_PREFIX}{}", random_secret()?);
    let token = TokenInfo {
        id: ulid::Ulid::new().to_string(),
        account: account.to_owned(),
        name: request.name,
        scopes: request.scopes,
        repos: request.repos,
        tool_grant: request.tool_grant,
        created_at: now,
        expires_at: now + request.lifetime_ms,
        last_used_at: None,
        revoked_at: None,
        revoked_by: None,
    };
    tx.execute(
        "INSERT INTO tokens (id, secret_sha256, account, name, scopes, repos, created_at, expires_at, tool_grant)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
        Some(vec![
            param_text(token.id.as_str()),
            param_blob(sha256(&secret)),
            param_text(account),
            param_text(token.name.as_str()),
            param_text(serde_json::to_string(&token.scopes)?),
            param_optional_text(
                token
                    .repos
                    .as_ref()
                    .map(serde_json::to_string)
                    .transpose()?,
            ),
            param_integer(token.created_at),
            param_integer(token.expires_at),
            param_optional_text(token.tool_grant.as_ref().map(serde_json::to_string).transpose()?),
        ]),
    )
    .await?;
    let data = json!({
        "id": token.id,
        "account": token.account,
        "name": token.name,
        "scopes": token.scopes,
        "repos": token.repos,
        "tool_grant": token.tool_grant,
        "expires_at": token.expires_at,
    });
    append(tx, SOURCE, "token.created", data).await?;
    Ok(Ok(NewToken { token, secret }))
}

/// Revokes token `id` in `tx` when `allowed` accepts its account, recording `token.revoked`.
/// Revoking a revoked token changes nothing.
async fn revoke_token(
    tx: &SqliteTransaction,
    id: &str,
    by: &str,
    allowed: impl Fn(&str) -> bool,
    now: i64,
) -> Result<Result<bool, TokenRefusal>> {
    let result = tx
        .execute(
            "SELECT account, revoked_at FROM tokens WHERE id = ?",
            Some(vec![param_text(id)]),
        )
        .await?;
    let Some(row) = result.rows.first() else {
        return Ok(Err(TokenRefusal::NotFound));
    };
    let account = text(row, 0)?;
    // Someone who may not revoke the token learns nothing about it either.
    if !allowed(&account) {
        return Ok(Err(TokenRefusal::NotFound));
    }
    if optional_integer(row, 1)?.is_some() {
        return Ok(Ok(false));
    }
    tx.execute(
        "UPDATE tokens SET revoked_at = ?, revoked_by = ? WHERE id = ?",
        Some(vec![param_integer(now), param_text(by), param_text(id)]),
    )
    .await?;
    append(
        tx,
        SOURCE,
        "token.revoked",
        json!({ "id": id, "account": account, "by": by }),
    )
    .await?;
    Ok(Ok(true))
}

impl Identity {
    async fn list_tokens(ctx: &Ctx<Self>, account: &str) -> Result<Vec<TokenInfo>> {
        let result = ctx
            .sql()
            .query(
                &format!(
                    "SELECT {TOKEN_COLUMNS} FROM tokens WHERE account = ?
                     ORDER BY created_at DESC, id DESC LIMIT ?"
                ),
                Some(vec![param_text(account), param_integer(LIST_TOKENS_LIMIT)]),
            )
            .await?;
        result.rows.iter().map(|row| token_from_row(row)).collect()
    }

    /// Creates a token for the account of `owner` (an identity reference, found or created),
    /// or for the account of session `session_id` when `owner` is `None`.
    async fn create_token(
        &self,
        ctx: &Ctx<Self>,
        owner: Option<String>,
        session_id: Option<String>,
        request: TokenRequest,
    ) -> Result<Result<NewToken, TokenRefusal>> {
        let request = match validate(request) {
            Ok(request) => request,
            Err(refusal) => return Ok(Err(refusal)),
        };
        let now = now_ms();
        let created = crate::sql::run_tx(ctx.sql(), "create_token", move |tx| async move {
            let account = match (owner, session_id) {
                (Some(owner), _) => match operator_account(&tx, &owner, true, now).await? {
                    Ok(Some(account)) => account,
                    Ok(None) | Err(_) => {
                        return Ok(Err(TokenRefusal::NotOwner { owner }));
                    }
                },
                (None, Some(session)) => match live_session(&tx, &session, now).await? {
                    Some((account, _)) => account,
                    None => return Ok(Err(TokenRefusal::NoSession)),
                },
                (None, None) => return Ok(Err(TokenRefusal::NoSession)),
            };
            insert_token(&tx, &account, request, now).await
        })
        .await?;
        if created.is_ok() {
            self.flush_later(ctx);
        }
        Ok(created)
    }

    async fn revoke(
        &self,
        ctx: &Ctx<Self>,
        id: String,
        by: String,
        allowed: impl Fn(&str) -> bool + Send + 'static,
    ) -> Result<Result<(), TokenRefusal>> {
        let now = now_ms();
        let revoked = crate::sql::run_tx(ctx.sql(), "revoke_token", move |tx| async move {
            revoke_token(&tx, &id, &by, allowed, now).await
        })
        .await?;
        if revoked == Ok(true) {
            self.flush_later(ctx);
        }
        Ok(revoked.map(|_| ()))
    }
}

/// The account the operator path acts on for `owner`, an identity reference: `Err` when
/// `owner` is not an owner, else its account, if it has one. A reference listed in `owners`
/// names its account, found or (with `create`) created; any other reference counts when the
/// account already holding it is an owner's, such as a DID the owner linked to an account the
/// configuration lists by subject.
async fn operator_account(
    tx: &SqliteTransaction,
    owner: &str,
    create: bool,
    now: i64,
) -> Result<Result<Option<String>, TokenRefusal>> {
    let refused = || TokenRefusal::NotOwner {
        owner: owner.to_owned(),
    };
    let Ok(reference) = owner.parse::<tartan_config::deployment::IdentityRef>() else {
        return Ok(Err(refused()));
    };
    let canonical = reference.canonical();
    let services = services()?;
    if services.is_owner(&[canonical.as_str()]) {
        return Ok(Ok(account_for_owner(tx, &canonical, create, now).await?));
    }
    let Some(account) = account_for_owner(tx, &canonical, false, now).await? else {
        return Ok(Err(refused()));
    };
    let owns = credential_facts(tx, &account)
        .await?
        .is_some_and(|facts| services.is_owner(&facts.references));
    Ok(if owns {
        Ok(Some(account))
    } else {
        Err(refused())
    })
}

/// The operator path's account for `owner`, if `owner` is an owner and has one.
async fn owner_account(
    ctx: &Ctx<Identity>,
    owner: &str,
) -> Result<Result<Option<String>, TokenRefusal>> {
    let owner = owner.to_owned();
    crate::sql::run_tx(ctx.sql(), "owner_account", move |tx| async move {
        operator_account(&tx, &owner, false, now_ms()).await
    })
    .await
}

impl Handler<CreateToken> for Identity {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        action: CreateToken,
    ) -> Result<Result<NewToken, TokenRefusal>> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "identity", CreateToken::NAME, async move {
            self.create_token(&ctx, None, Some(action.session_id), action.request)
                .await
        })
        .await
    }
}

impl Handler<ListTokens> for Identity {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: ListTokens) -> Result<Vec<TokenInfo>> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "identity", ListTokens::NAME, async move {
            Self::list_tokens(&ctx, &action.account).await
        })
        .await
    }
}

impl Handler<RevokeToken> for Identity {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        action: RevokeToken,
    ) -> Result<Result<(), TokenRefusal>> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "identity", RevokeToken::NAME, async move {
            let by = action.by.clone();
            let asking = action.by.clone();
            let facts = crate::sql::run_tx(ctx.sql(), "revoker", move |tx| async move {
                credential_facts(&tx, &asking).await
            })
            .await?;
            let by_owner =
                facts.is_some_and(|facts| services().is_ok_and(|s| s.is_owner(&facts.references)));
            self.revoke(&ctx, action.id, action.by, move |account| {
                by_owner || account == by
            })
            .await
        })
        .await
    }
}

impl Handler<AdminCreateToken> for Identity {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        action: AdminCreateToken,
    ) -> Result<Result<NewToken, TokenRefusal>> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "identity", AdminCreateToken::NAME, async move {
            self.create_token(&ctx, Some(action.owner), None, action.request)
                .await
        })
        .await
    }
}

impl Handler<AdminListTokens> for Identity {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        action: AdminListTokens,
    ) -> Result<Result<Vec<TokenInfo>, TokenRefusal>> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "identity", AdminListTokens::NAME, async move {
            match owner_account(&ctx, &action.owner).await? {
                Ok(Some(account)) => Ok(Ok(Self::list_tokens(&ctx, &account).await?)),
                Ok(None) => Ok(Ok(Vec::new())),
                Err(refusal) => Ok(Err(refusal)),
            }
        })
        .await
    }
}

impl Handler<AdminRevokeToken> for Identity {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        action: AdminRevokeToken,
    ) -> Result<Result<(), TokenRefusal>> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "identity", AdminRevokeToken::NAME, async move {
            let account = match owner_account(&ctx, &action.owner).await? {
                Ok(Some(account)) => account,
                Ok(None) => return Ok(Err(TokenRefusal::NotFound)),
                Err(refusal) => return Ok(Err(refusal)),
            };
            self.revoke(&ctx, action.id, OPERATOR.to_owned(), move |holder| {
                holder == account
            })
            .await
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request() -> TokenRequest {
        TokenRequest {
            name: "ci".into(),
            scopes: vec![TokenScope::Read],
            repos: None,
            tool_grant: None,
            expires_in_days: 30,
        }
    }

    fn refused(request: TokenRequest) -> bool {
        matches!(validate(request), Err(TokenRefusal::Invalid { .. }))
    }

    #[test]
    fn accepts_a_plain_request() {
        let validated = validate(request()).expect("valid");
        assert_eq!(validated.scopes, vec![TokenScope::Read]);
        assert_eq!(validated.lifetime_ms, 30 * DAY_MS);
    }

    #[test]
    fn a_grant_can_only_extend_read_on_one_exact_repository() {
        let grant = ToolGrant {
            project: "website".into(),
            extension: "delivery.tartan.rawkode.academy".into(),
            tool: "claim".into(),
            pin: "install.digest".into(),
        };
        let granted = || TokenRequest {
            repos: Some(vec!["acme/mono".into()]),
            tool_grant: Some(grant.clone()),
            ..request()
        };
        let valid = validate(granted()).expect("a single grant");
        assert_eq!(valid.scopes, [TokenScope::Read]);
        assert_eq!(valid.tool_grant, Some(grant.clone()));
        for repos in [
            None,
            Some(vec!["acme/*".into()]),
            Some(vec!["acme/mono".into(), "acme/docs".into()]),
        ] {
            assert!(refused(TokenRequest { repos, ..granted() }));
        }
        for scope in [TokenScope::Write, TokenScope::Admin] {
            assert!(refused(TokenRequest {
                scopes: vec![TokenScope::Read, scope],
                ..granted()
            }));
        }
        for bad in [
            ToolGrant {
                project: "../website".into(),
                ..grant.clone()
            },
            ToolGrant {
                tool: "*".into(),
                ..grant.clone()
            },
            ToolGrant {
                extension: "acme/tools".into(),
                ..grant.clone()
            },
            ToolGrant {
                pin: "install".into(),
                ..grant.clone()
            },
            ToolGrant {
                pin: "install.".into(),
                ..grant.clone()
            },
        ] {
            assert!(refused(TokenRequest {
                tool_grant: Some(bad),
                ..granted()
            }));
        }
    }

    #[test]
    fn refuses_malformed_requests() {
        assert!(refused(TokenRequest {
            expires_in_days: 400,
            ..request()
        }));
        assert!(refused(TokenRequest {
            expires_in_days: 0,
            ..request()
        }));
        assert!(refused(TokenRequest {
            scopes: vec![],
            ..request()
        }));
        assert!(refused(TokenRequest {
            scopes: vec![TokenScope::Read, TokenScope::Read],
            ..request()
        }));
        assert!(refused(TokenRequest {
            name: " ".into(),
            ..request()
        }));
        for repos in [
            vec![],
            vec!["acme/".to_owned()],
            vec!["Acme/api".to_owned()],
            vec!["acme/*/x".to_owned()],
            vec!["*/api".to_owned()],
            vec!["*".to_owned()],
            vec!["acme/api".to_owned(), "acme/api".to_owned()],
        ] {
            assert!(
                refused(TokenRequest {
                    repos: Some(repos.clone()),
                    ..request()
                }),
                "{repos:?}"
            );
        }
    }

    #[test]
    fn entries_follow_what_moved() {
        let moved = |kind, from: &str, to: &str| super::Moved {
            kind,
            from: from.parse().expect("a path"),
            to: to.parse().expect("a path"),
        };
        let list = |entries: &[&str]| entries.iter().map(|e| (*e).to_owned()).collect::<Vec<_>>();
        let nested = moved(NodeKind::Repo, "academy", "academy/monorepo");
        let entries = list(&["academy", "academy/*", "academy-two"]);
        assert_eq!(
            super::moved_entries(&entries, &nested),
            Some(list(&["academy/monorepo", "academy/*", "academy-two"]))
        );
        assert_eq!(super::moved_entries(&list(&["other"]), &nested), None);
        let group = moved(NodeKind::Group, "acme/old", "acme/new");
        let entries = list(&["acme/old/*", "acme/old/api", "acme/new/api", "acme/older"]);
        assert_eq!(
            super::moved_entries(&entries, &group),
            Some(list(&["acme/new/*", "acme/new/api", "acme/older"]))
        );
    }

    #[test]
    fn repository_entries() {
        assert!(valid_repo_entry("acme/api"));
        assert!(valid_repo_entry("acme/*"));
        assert!(valid_repo_entry("notes"), "a top-level repository");
        assert!(valid_repo_entry("acme/platform/api"));
        assert!(valid_repo_entry("acme/platform/*"));
        assert!(!valid_repo_entry("acme/a*"));
        assert!(!valid_repo_entry("*"));
        assert!(!valid_repo_entry("acme/*/api"));
        assert!(!valid_repo_entry("acme//api"));
        assert!(!valid_repo_entry("Acme/api"));
    }
}
