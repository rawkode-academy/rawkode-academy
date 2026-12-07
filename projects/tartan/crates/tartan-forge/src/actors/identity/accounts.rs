//! Forge accounts and their identities (design `oidc-accounts` D1): OpenID Connect sign-in,
//! linking an ATProto identity, and the facts a credential carries to the gateway.

use std::sync::Arc;

use anyhow::{Result, bail};
use rivetkit::prelude::*;
use rivetkit::{SqliteDb, SqliteTransaction};
use serde_json::json;
use tartan_config::deployment::IdentityRef;
use tartan_identity_api::{
    ACCOUNT_PREFIX, Account, AccountIdentity, Accounts, KnownAs, LinkAtproto, Linked, SessionKind,
    SignInOidc, SignedInOidc, UnlinkAtproto, is_account_id, status_is_inactive,
};

use super::sessions::insert_session;
use super::{Identity, SOURCE, is_display_text, parse_did};
use crate::event_log::append;
use crate::sql::{
    integer, now_ms, optional_text, param_integer, param_optional_text, param_text, text,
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
/// finds the account whose identity last asserted that verified email.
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

impl Handler<SignInOidc> for Identity {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: SignInOidc) -> Result<SignedInOidc> {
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
        let now = now_ms();
        let signed_in = ctx
            .sql()
            .transaction(
                move |tx| async move {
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
                            tx.execute(
                                "UPDATE identities SET email = ?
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
                },
                SqliteTransactionOptions {
                    name: Some("sign_in_oidc"),
                    timeout: None,
                },
            )
            .await?;
        self.flush_later(&ctx);
        Ok(signed_in)
    }
}

impl Handler<LinkAtproto> for Identity {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: LinkAtproto) -> Result<Linked> {
        require_account(&action.account)?;
        parse_did(&action.did)?;
        let now = now_ms();
        let (account, did, handle) = (action.account, action.did, action.handle);
        let link_did = did.clone();
        let linked = ctx
            .sql()
            .transaction(
                move |tx| async move {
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
                },
                SqliteTransactionOptions {
                    name: Some("link_atproto"),
                    timeout: None,
                },
            )
            .await?;
        if let Linked::Linked { replaced } = &linked {
            self.know(&ctx, &link_did, KnownAs::Linked).await?;
            if let Some(old) = replaced {
                forget_linked(&ctx, old).await?;
            }
            self.flush_later(&ctx);
        }
        Ok(linked)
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

/// Drops the `linked` reason from `did`, which no account holds any more.
async fn forget_linked(ctx: &Ctx<Identity>, did: &str) -> Result<()> {
    let known = ctx
        .sql()
        .query(
            "SELECT known_as FROM people WHERE did = ?",
            Some(vec![param_text(did)]),
        )
        .await?;
    let Some(row) = known.rows.first() else {
        return Ok(());
    };
    let mut known_as: Vec<KnownAs> = serde_json::from_str(&text(row, 0)?).unwrap_or_default();
    known_as.retain(|reason| *reason != KnownAs::Linked);
    ctx.sql()
        .execute(
            "UPDATE people SET known_as = ? WHERE did = ?",
            Some(vec![
                param_text(serde_json::to_string(&known_as)?),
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
        require_account(&action.account)?;
        let account = action.account;
        let unlinked = ctx
            .sql()
            .transaction(
                move |tx| async move { unlink(&tx, &account).await },
                SqliteTransactionOptions {
                    name: Some("unlink_atproto"),
                    timeout: None,
                },
            )
            .await?;
        if let Some(did) = &unlinked {
            forget_linked(&ctx, did).await?;
            self.flush_later(&ctx);
        }
        Ok(unlinked)
    }
}

impl Handler<Accounts> for Identity {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        action: Accounts,
    ) -> Result<Vec<Option<Account>>> {
        if action.ids.len() > ACCOUNTS_LIMIT {
            bail!("at most {ACCOUNTS_LIMIT} accounts per lookup");
        }
        let mut accounts = Vec::with_capacity(action.ids.len());
        for id in &action.ids {
            accounts.push(load_account(ctx.sql(), id).await?);
        }
        Ok(accounts)
    }
}

/// Everything the forge knows about account `id`.
async fn load_account(db: &SqliteDb, id: &str) -> Result<Option<Account>> {
    let found = db
        .query(
            "SELECT name, created_at FROM accounts WHERE id = ?",
            Some(vec![param_text(id)]),
        )
        .await?;
    let Some(row) = found.rows.first() else {
        return Ok(None);
    };
    let (name, created_at) = (optional_text(row, 0)?, integer(row, 1)?);
    let rows = db
        .query(
            "SELECT i.kind, i.provider, i.subject, i.email, i.linked_at, p.handle, p.status
             FROM identities i
             LEFT JOIN people p ON i.kind = 'atproto' AND p.did = i.subject
             WHERE i.account = ? ORDER BY i.linked_at, i.subject",
            Some(vec![param_text(id)]),
        )
        .await?;
    let mut identities = Vec::new();
    let (mut did, mut handle) = (None, None);
    for row in &rows.rows {
        let linked_at = integer(row, 4)?;
        match text(row, 0)?.as_str() {
            "oidc" => identities.push(AccountIdentity::Oidc {
                provider: text(row, 1)?,
                subject: text(row, 2)?,
                email: optional_text(row, 3)?,
                linked_at,
            }),
            "atproto" => {
                let subject = text(row, 2)?;
                let shown = optional_text(row, 5)?;
                did = Some(subject.clone());
                handle.clone_from(&shown);
                identities.push(AccountIdentity::Atproto {
                    did: subject,
                    handle: shown,
                    status: optional_text(row, 6)?.unwrap_or_else(|| "active".to_owned()),
                    linked_at,
                });
            }
            _ => {}
        }
    }
    Ok(Some(Account {
        id: id.to_owned(),
        name,
        did,
        handle,
        identities,
        created_at,
    }))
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
