//! Forge accounts and their identities (design `oidc-accounts` D1): OpenID Connect sign-in,
//! linking an ATProto identity, and the facts a credential carries to the gateway.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use anyhow::{Result, bail};
use rivetkit::prelude::*;
use rivetkit::{SqliteDb, SqliteTransaction};
use serde_json::json;
use tartan_config::deployment::IdentityRef;
use tartan_identity_api::{
    ACCOUNT_PREFIX, Account, AccountIdentity, Accounts, AccountsNamed, KnownAs, LinkAtproto,
    Linked, SessionKind, SignInOidc, SignedInOidc, UnlinkAtproto, is_account_id,
    status_is_inactive,
};

use super::people::{decode_known_as, encode_known_as};
use super::sessions::insert_session;
use super::{Identity, SOURCE, is_display_text, parse_did};
use crate::actors::{CallerSpan, trace_actor_rpc};
use crate::event_log::append;
use crate::sql::{
    SQL_VAR_CHUNK, integer, now_ms, optional_text, param_integer, param_optional_text, param_text,
    placeholders, run_tx, text,
};

/// The longest display name kept, in characters.
const MAX_NAME_CHARS: usize = 128;
/// The longest email kept, in bytes.
const MAX_EMAIL_BYTES: usize = 254;
/// The most accounts one `Accounts` call looks up.
const ACCOUNTS_LIMIT: usize = 1000;

/// A new account id: [`ACCOUNT_PREFIX`] and a lowercase ULID.
pub(super) fn new_account_id() -> String {
    format!(
        "{ACCOUNT_PREFIX}{}",
        ulid::Ulid::new().to_string().to_lowercase()
    )
}

/// Fails unless `account` is an account id.
pub(super) fn require_account(account: &str) -> Result<()> {
    if !is_account_id(account) {
        bail!("{account:?} is not an account id");
    }
    Ok(())
}

/// A display name as kept: trimmed, cut to [`MAX_NAME_CHARS`], `None` when empty or not
/// printable.
fn clean_name(name: Option<String>) -> Option<String> {
    let name = name?
        .trim()
        .chars()
        .take(MAX_NAME_CHARS)
        .collect::<String>();
    is_display_text(&name, MAX_NAME_CHARS).then_some(name)
}

/// An email as kept: lower case, `None` when it is not a plausible address.
fn clean_email(email: Option<String>) -> Option<String> {
    let email = email?.trim().to_lowercase();
    let plausible = email.len() <= MAX_EMAIL_BYTES
        && email
            .split_once('@')
            .is_some_and(|(local, domain)| !local.is_empty() && !domain.is_empty())
        && !email.chars().any(|c| c.is_whitespace() || c.is_control());
    plausible.then_some(email)
}

/// What the gateway needs about the account a credential belongs to.
#[derive(Debug)]
pub(super) struct CredentialFacts {
    pub(super) name: Option<String>,
    pub(super) did: Option<String>,
    pub(super) references: Vec<String>,
}

/// The facts of `account`, or `None` when it does not exist.
pub(super) async fn credential_facts(
    tx: &SqliteTransaction,
    account: &str,
) -> Result<Option<CredentialFacts>> {
    let found = tx
        .execute(
            "SELECT name FROM accounts WHERE id = ?",
            Some(vec![param_text(account)]),
        )
        .await?;
    let Some(row) = found.rows.first() else {
        return Ok(None);
    };
    let name = optional_text(row, 0)?;
    let identities = tx
        .execute(
            "SELECT i.kind, i.provider, i.subject, i.email, p.status FROM identities i
             LEFT JOIN people p ON i.kind = 'atproto' AND p.did = i.subject
             WHERE i.account = ? ORDER BY i.linked_at, i.subject",
            Some(vec![param_text(account)]),
        )
        .await?;
    let mut did = None;
    let mut references = Vec::new();
    for row in &identities.rows {
        let (kind, provider, subject) = (text(row, 0)?, text(row, 1)?, text(row, 2)?);
        match kind.as_str() {
            "oidc" => {
                references.push(IdentityRef::subject(&provider, &subject));
                if let Some(email) = optional_text(row, 3)? {
                    references.push(IdentityRef::email(&provider, &email));
                }
            }
            "atproto" => {
                let status = optional_text(row, 4)?.unwrap_or_else(|| "active".to_owned());
                if !status_is_inactive(&status) {
                    references.push(subject.clone());
                }
                did = Some(subject);
            }
            _ => {}
        }
    }
    let usernames = tx
        .execute(
            "SELECT username FROM usernames WHERE account = ? ORDER BY claimed_at, username",
            Some(vec![param_text(account)]),
        )
        .await?;
    for row in &usernames.rows {
        references.push(IdentityRef::user(&text(row, 0)?));
    }
    Ok(Some(CredentialFacts {
        name,
        did,
        references,
    }))
}

/// The account `did` is linked to, if any.
pub(super) async fn account_of_did(db: &SqliteDb, did: &str) -> Result<Option<String>> {
    let found = db
        .query(
            "SELECT account FROM identities WHERE kind = 'atproto' AND provider = '' AND subject = ?",
            Some(vec![param_text(did)]),
        )
        .await?;
    found.rows.first().map(|row| text(row, 0)).transpose()
}

/// Inserts a new account in `tx`, recording `account.created`.
async fn create_account(tx: &SqliteTransaction, name: Option<String>, now: i64) -> Result<String> {
    let id = new_account_id();
    tx.execute(
        "INSERT INTO accounts (id, name, created_at) VALUES (?, ?, ?)",
        Some(vec![
            param_text(id.as_str()),
            param_optional_text(name.clone()),
            param_integer(now),
        ]),
    )
    .await?;
    append(
        tx,
        SOURCE,
        "account.created",
        json!({ "account": id, "name": name }),
    )
    .await?;
    Ok(id)
}

/// The account holding the identity `owner` names (a canonical identity reference), creating
/// it when `create` is set and the reference is a subject or a DID. An email reference only
/// finds the account whose identity last asserted that verified email, and a username the
/// account that has it.
pub(super) async fn account_for_owner(
    tx: &SqliteTransaction,
    owner: &str,
    create: bool,
    now: i64,
) -> Result<Option<String>> {
    let Ok(reference) = owner.parse::<IdentityRef>() else {
        return Ok(None);
    };
    let (kind, provider, subject) = match &reference {
        IdentityRef::Subject { provider, subject } => ("oidc", provider.as_str(), subject.clone()),
        IdentityRef::Did(did) => ("atproto", "", did.as_str().to_owned()),
        IdentityRef::Username(username) => {
            let found = tx
                .execute(
                    "SELECT account FROM usernames WHERE username = ?",
                    Some(vec![param_text(username.as_str())]),
                )
                .await?;
            return found.rows.first().map(|row| text(row, 0)).transpose();
        }
        IdentityRef::Email { provider, email } => {
            let found = tx
                .execute(
                    "SELECT account FROM identities WHERE kind = 'oidc' AND provider = ? AND email = ?
                     ORDER BY linked_at LIMIT 1",
                    Some(vec![param_text(provider.as_str()), param_text(email.as_str())]),
                )
                .await?;
            return found.rows.first().map(|row| text(row, 0)).transpose();
        }
    };
    let found = tx
        .execute(
            "SELECT account FROM identities WHERE kind = ? AND provider = ? AND subject = ?",
            Some(vec![
                param_text(kind),
                param_text(provider),
                param_text(subject.as_str()),
            ]),
        )
        .await?;
    if let Some(row) = found.rows.first() {
        return Ok(Some(text(row, 0)?));
    }
    if !create {
        return Ok(None);
    }
    let account = create_account(tx, None, now).await?;
    insert_identity(tx, kind, provider, &subject, &account, None, now).await?;
    Ok(Some(account))
}

async fn insert_identity(
    tx: &SqliteTransaction,
    kind: &str,
    provider: &str,
    subject: &str,
    account: &str,
    email: Option<String>,
    now: i64,
) -> Result<()> {
    tx.execute(
        "INSERT INTO identities (kind, provider, subject, account, email, linked_at)
         VALUES (?, ?, ?, ?, ?, ?)",
        Some(vec![
            param_text(kind),
            param_text(provider),
            param_text(subject),
            param_text(account),
            param_optional_text(email),
            param_integer(now),
        ]),
    )
    .await?;
    let data = if kind == "atproto" {
        json!({ "account": account, "kind": kind, "did": subject })
    } else {
        json!({ "account": account, "kind": kind, "provider": provider, "subject": subject })
    };
    append(tx, SOURCE, "identity.linked", data).await?;
    Ok(())
}

/// Gives `username` to `account`, unless another account has had it: a provider may let somebody
/// else take a username that was given up, and they must not get what its first holder has.
async fn claim_username(
    tx: &SqliteTransaction,
    username: &str,
    account: &str,
    now: i64,
) -> Result<()> {
    tx.execute(
        "INSERT INTO usernames (username, account, claimed_at) VALUES (?, ?, ?)
         ON CONFLICT (username) DO NOTHING",
        Some(vec![
            param_text(username),
            param_text(account),
            param_integer(now),
        ]),
    )
    .await?;
    let holder = tx
        .execute(
            "SELECT account FROM usernames WHERE username = ?",
            Some(vec![param_text(username)]),
        )
        .await?;
    if let Some(row) = holder.rows.first()
        && text(row, 0)? != account
    {
        tracing::warn!(username, account, "the username belongs to another account");
    }
    Ok(())
}

impl Handler<SignInOidc> for Identity {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: SignInOidc) -> Result<SignedInOidc> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "identity", SignInOidc::NAME, async move {
            let result: Result<SignedInOidc> = async {
                if !tartan_config::identity_ref::is_provider_id(&action.provider) {
                    bail!("{:?} is not a provider id", action.provider);
                }
                if action.subject.is_empty()
                    || action.subject.len() > 255
                    || action.subject.chars().any(char::is_control)
                {
                    bail!("the subject is empty, longer than 255 bytes or has control characters");
                }
                let name = clean_name(action.name);
                let email = clean_email(action.email);
                let username = action
                    .username
                    .and_then(|name| tartan_config::identity_ref::username(&name));
                let now = now_ms();
                let signed_in = run_tx(ctx.sql(), "sign_in_oidc", move |tx| async move {
                    let found = tx
                        .execute(
                            "SELECT account FROM identities
                             WHERE kind = 'oidc' AND provider = ? AND subject = ?",
                            Some(vec![
                                param_text(action.provider.as_str()),
                                param_text(action.subject.as_str()),
                            ]),
                        )
                        .await?;
                    let (account, created) = match found.rows.first() {
                        Some(row) => {
                            let account = text(row, 0)?;
                            // Preserve a previously verified email if the provider omits it on a
                            // later login.
                            tx.execute(
                                "UPDATE identities SET email = COALESCE(?, email)
                                 WHERE kind = 'oidc' AND provider = ? AND subject = ?",
                                Some(vec![
                                    param_optional_text(email.clone()),
                                    param_text(action.provider.as_str()),
                                    param_text(action.subject.as_str()),
                                ]),
                            )
                            .await?;
                            (account, false)
                        }
                        None => {
                            let account = create_account(&tx, name.clone(), now).await?;
                            insert_identity(
                                &tx,
                                "oidc",
                                &action.provider,
                                &action.subject,
                                &account,
                                email.clone(),
                                now,
                            )
                            .await?;
                            (account, true)
                        }
                    };
                    // A provider that stops sending a name keeps the last one.
                    tx.execute(
                        "UPDATE accounts SET name = COALESCE(?, name), last_signed_in_at = ?
                         WHERE id = ?",
                        Some(vec![
                            param_optional_text(name),
                            param_integer(now),
                            param_text(account.as_str()),
                        ]),
                    )
                    .await?;
                    if let Some(username) = username {
                        claim_username(&tx, &username, &account, now).await?;
                    }
                    let session =
                        insert_session(&tx, &account, SessionKind::Browser, action.device, now)
                            .await?;
                    append(
                        &tx,
                        SOURCE,
                        "account.signed_in",
                        json!({ "account": account, "provider": action.provider }),
                    )
                    .await?;
                    Ok(SignedInOidc { session, created })
                })
                .await?;
                self.flush_later(&ctx);
                Ok(signed_in)
            }
            .await;
            let outcome = if result.is_ok() { "ok" } else { "error" };
            tartan_telemetry::metrics().record_identity_auth("oidc", outcome);
            result
        })
        .await
    }
}

impl Handler<LinkAtproto> for Identity {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: LinkAtproto) -> Result<Linked> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "identity", LinkAtproto::NAME, async move {
            require_account(&action.account)?;
            parse_did(&action.did)?;
            let now = now_ms();
            let (account, did, handle) = (action.account, action.did, action.handle);
            let link_did = did.clone();
            let linked = run_tx(ctx.sql(), "link_atproto", move |tx| async move {
                let exists = tx
                    .execute(
                        "SELECT 1 FROM accounts WHERE id = ?",
                        Some(vec![param_text(account.as_str())]),
                    )
                    .await?;
                if exists.rows.is_empty() {
                    return Ok(Linked::NoAccount);
                }
                if let Some(holder) = tx
                    .execute(
                        "SELECT account FROM identities
                         WHERE kind = 'atproto' AND provider = '' AND subject = ?",
                        Some(vec![param_text(did.as_str())]),
                    )
                    .await?
                    .rows
                    .first()
                {
                    return Ok(if text(holder, 0)? == account {
                        Linked::Unchanged
                    } else {
                        Linked::AlreadyLinked
                    });
                }
                let replaced = unlink(&tx, &account).await?;
                insert_identity(&tx, "atproto", "", &did, &account, None, now).await?;
                if let Some(old) = &replaced {
                    forget_linked_in(&tx, old).await?;
                }
                if let Some(handle) = &handle {
                    tx.execute(
                        "INSERT INTO people (did, known_as, first_seen_at) VALUES (?, '[]', ?)
                         ON CONFLICT (did) DO NOTHING",
                        Some(vec![param_text(did.as_str()), param_integer(now)]),
                    )
                    .await?;
                    tx.execute(
                        "UPDATE people SET handle = ?, handle_checked_at = ? WHERE did = ?",
                        Some(vec![
                            param_text(handle.as_str()),
                            param_integer(now),
                            param_text(did.as_str()),
                        ]),
                    )
                    .await?;
                }
                Ok(Linked::Linked { replaced })
            })
            .await?;
            if let Linked::Linked { .. } = &linked {
                self.know(&ctx, &link_did, KnownAs::Linked).await?;
                self.flush_later(&ctx);
            }
            Ok(linked)
        })
        .await
    }
}

/// Removes `account`'s ATProto identity in `tx`, recording `identity.unlinked`; answers the DID.
async fn unlink(tx: &SqliteTransaction, account: &str) -> Result<Option<String>> {
    let removed = tx
        .execute(
            "DELETE FROM identities WHERE kind = 'atproto' AND account = ? RETURNING subject",
            Some(vec![param_text(account)]),
        )
        .await?;
    let Some(row) = removed.rows.first() else {
        return Ok(None);
    };
    let did = text(row, 0)?;
    append(
        tx,
        SOURCE,
        "identity.unlinked",
        json!({ "account": account, "kind": "atproto", "did": did }),
    )
    .await?;
    Ok(Some(did))
}

/// Drops the `linked` reason from `did` atomically inside `tx`.
async fn forget_linked_in(tx: &SqliteTransaction, did: &str) -> Result<()> {
    let known = tx
        .execute(
            "SELECT known_as FROM people WHERE did = ?",
            Some(vec![param_text(did)]),
        )
        .await?;
    let Some(row) = known.rows.first() else {
        return Ok(());
    };
    let mut known_as = decode_known_as(&text(row, 0)?);
    known_as.retain(|reason| *reason != KnownAs::Linked);
    tx.execute(
        "UPDATE people SET known_as = ? WHERE did = ?",
        Some(vec![
            param_text(encode_known_as(&known_as)),
            param_text(did),
        ]),
    )
    .await?;
    Ok(())
}

impl Handler<UnlinkAtproto> for Identity {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        action: UnlinkAtproto,
    ) -> Result<Option<String>> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "identity", UnlinkAtproto::NAME, async move {
            require_account(&action.account)?;
            let account = action.account;
            let unlinked = run_tx(ctx.sql(), "unlink_atproto", move |tx| async move {
                let unlinked = unlink(&tx, &account).await?;
                if let Some(did) = &unlinked {
                    forget_linked_in(&tx, did).await?;
                }
                Ok(unlinked)
            })
            .await?;
            if unlinked.is_some() {
                self.flush_later(&ctx);
            }
            Ok(unlinked)
        })
        .await
    }
}

impl Handler<Accounts> for Identity {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        action: Accounts,
    ) -> Result<Vec<Option<Account>>> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "identity", Accounts::NAME, async move {
            if action.ids.len() > ACCOUNTS_LIMIT {
                bail!("at most {ACCOUNTS_LIMIT} accounts per lookup");
            }
            if action.ids.is_empty() {
                return Ok(Vec::new());
            }
            let mut unique: Vec<&str> = Vec::with_capacity(action.ids.len());
            let mut seen = HashSet::with_capacity(action.ids.len());
            for id in &action.ids {
                if seen.insert(id.as_str()) {
                    unique.push(id.as_str());
                }
            }
            let mut by_id: HashMap<String, Account> = HashMap::with_capacity(unique.len());
            for chunk in unique.chunks(SQL_VAR_CHUNK) {
                let marks = placeholders(chunk.len());
                let params: Vec<_> = chunk.iter().map(|id| param_text(*id)).collect();
                let account_rows = ctx
                    .sql()
                    .query(
                        &format!(
                            "SELECT id, name, created_at,
                                    (SELECT username FROM usernames WHERE account = accounts.id
                                     ORDER BY claimed_at DESC LIMIT 1)
                             FROM accounts WHERE id IN ({marks})"
                        ),
                        Some(params.clone()),
                    )
                    .await?;
                for row in &account_rows.rows {
                    let id = text(row, 0)?;
                    by_id.insert(
                        id.clone(),
                        Account {
                            id,
                            name: optional_text(row, 1)?,
                            did: None,
                            handle: None,
                            username: optional_text(row, 3)?,
                            identities: Vec::new(),
                            created_at: integer(row, 2)?,
                        },
                    );
                }
                let identity_rows = ctx
                    .sql()
                    .query(
                        &format!(
                            "SELECT i.account, i.kind, i.provider, i.subject, i.email, i.linked_at,
                                    p.handle, p.status
                             FROM identities i
                             LEFT JOIN people p ON i.kind = 'atproto' AND p.did = i.subject
                             WHERE i.account IN ({marks})
                             ORDER BY i.linked_at, i.subject"
                        ),
                        Some(params),
                    )
                    .await?;
                for row in &identity_rows.rows {
                    let account_id = text(row, 0)?;
                    let Some(account) = by_id.get_mut(&account_id) else {
                        continue;
                    };
                    let linked_at = integer(row, 5)?;
                    match text(row, 1)?.as_str() {
                        "oidc" => account.identities.push(AccountIdentity::Oidc {
                            provider: text(row, 2)?,
                            subject: text(row, 3)?,
                            email: optional_text(row, 4)?,
                            linked_at,
                        }),
                        "atproto" => {
                            let subject = text(row, 3)?;
                            let shown = optional_text(row, 6)?;
                            account.did = Some(subject.clone());
                            account.handle.clone_from(&shown);
                            account.identities.push(AccountIdentity::Atproto {
                                did: subject,
                                handle: shown,
                                status: optional_text(row, 7)?
                                    .unwrap_or_else(|| "active".to_owned()),
                                linked_at,
                            });
                        }
                        _ => {}
                    }
                }
            }
            Ok(action.ids.iter().map(|id| by_id.get(id).cloned()).collect())
        })
        .await
    }
}

impl Handler<AccountsNamed> for Identity {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: AccountsNamed) -> Result<Vec<String>> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "identity", AccountsNamed::NAME, async move {
            run_tx(ctx.sql(), "accounts_named", move |tx| async move {
                let mut found = BTreeSet::new();
                for reference in &action.references {
                    let Ok(parsed) = reference.parse::<IdentityRef>() else {
                        continue;
                    };
                    let (query, params) = match &parsed {
                        IdentityRef::Subject { provider, subject } => (
                            "SELECT account FROM identities
                             WHERE kind = 'oidc' AND provider = ? AND subject = ?",
                            vec![param_text(provider.as_str()), param_text(subject.as_str())],
                        ),
                        IdentityRef::Email { provider, email } => (
                            "SELECT account FROM identities
                             WHERE kind = 'oidc' AND provider = ? AND lower(email) = ?",
                            vec![param_text(provider.as_str()), param_text(email.as_str())],
                        ),
                        IdentityRef::Username(username) => (
                            "SELECT account FROM usernames WHERE username = ?",
                            vec![param_text(username.as_str())],
                        ),
                        IdentityRef::Did(did) => (
                            "SELECT account FROM identities
                             WHERE kind = 'atproto' AND subject = ?",
                            vec![param_text(did.as_str())],
                        ),
                    };
                    for row in &tx.execute(query, Some(params)).await?.rows {
                        let account = text(row, 0)?;
                        // What decides is the same as for a sign-in, such as a DID's status.
                        let facts = credential_facts(&tx, &account).await?;
                        if facts.is_some_and(|facts| facts.references.contains(reference)) {
                            found.insert(account);
                        }
                    }
                }
                Ok(found.into_iter().collect())
            })
            .await
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn account_ids_are_valid() {
        let id = new_account_id();
        assert!(is_account_id(&id), "{id}");
        assert!(require_account(&id).is_ok());
        assert!(require_account("did:plc:aaaaaaaaaaaaaaaaaaaaaaaa").is_err());
    }

    #[test]
    fn names_and_emails_are_cleaned() {
        assert_eq!(clean_name(Some("  Ada  ".into())), Some("Ada".into()));
        assert_eq!(clean_name(Some(" ".into())), None);
        assert_eq!(clean_name(Some("a\u{7}b".into())), None);
        assert_eq!(
            clean_name(Some("x".repeat(200))).map(|n| n.len()),
            Some(MAX_NAME_CHARS)
        );
        assert_eq!(
            clean_email(Some(" Ada@Example.COM ".into())),
            Some("ada@example.com".into())
        );
        assert_eq!(clean_email(Some("ada".into())), None);
        assert_eq!(clean_email(Some("a b@example.com".into())), None);
    }
}
