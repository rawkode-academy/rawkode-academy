//! Team vaults: creating, sharing, joining and managing members.
//!
//! Keys are wrapped only to accounts whose fingerprint the user confirmed,
//! as in the CLI: the engine refuses to share with an unconfirmed account,
//! and confirming checks the published root key against the fingerprint the
//! user compared out of band.

use dern_core::bundle::TrustAnchor;
use dern_core::engine::PERSONAL_SKEY;
use dern_core::membership::Role;
use dern_core::ports::{Clock as _, Directory as _, SpacePolicy, SystemClock};
use dern_core::vault::VaultRef;

use crate::{DernClient, DernError, MobileEngine, ReauthTicket, Result, VaultSummary};

/// An account the user is about to share with, or whose vault they are
/// about to join.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AccountCheck {
    /// Its DID.
    pub did: String,
    /// The fingerprint of the root key it publishes now: compare it with
    /// what they see in Account, in person or over a channel you trust.
    pub fingerprint: String,
    /// This device already pinned its root key; nothing to compare.
    pub confirmed: bool,
}

/// A member of a vault.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MemberInfo {
    /// Their DID.
    pub did: String,
    /// `owner`, `writer` or `reader`.
    pub role: String,
    /// When their access ends (Unix seconds), at the next sweep.
    pub expires_at: Option<u64>,
    /// Their time is up: a sweep removes them.
    pub expired: bool,
    /// This device pinned their root key.
    pub confirmed: bool,
    /// It is this account.
    pub me: bool,
}

/// What to send someone after sharing a vault with them.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ShareInvite {
    /// The vault's `at:space/...` reference.
    pub reference: String,
    /// This account's trust anchor (`<did>#<fingerprint>`), for them to
    /// check when they join.
    pub anchor: String,
}

#[uniffi::export(async_runtime = "tokio")]
impl DernClient {
    /// Creates a vault. A personal vault can never be shared. New vaults
    /// start with the personal vault's config, as in the CLI, so items can
    /// move between them.
    pub async fn create_vault(&self, name: String, personal: bool) -> Result<VaultSummary> {
        let engine = self.engine().await?;
        let name = name.trim();
        if name.is_empty() {
            return Err(DernError::new("give the vault a name"));
        }
        let policy = if personal {
            SpacePolicy::Personal
        } else {
            SpacePolicy::Members
        };
        let vault = engine.create_vault(name, policy, None).await?;
        let personal_vault = VaultRef::parse(&format!(
            "at:space/{}/{}/{PERSONAL_SKEY}",
            engine.identity().did,
            dern_core::nsid::VAULT_SPACE
        ))?;
        if let Some(cfg) = MobileEngine::config_of(&engine.open_vault(&personal_vault).await?) {
            engine.put_config(&vault, cfg.module, None).await?;
        }
        summary(&engine, &vault).await
    }

    /// Resolves a handle or DID and fetches the fingerprint it publishes,
    /// for the user to compare before sharing with it.
    pub async fn check_account(&self, account: String) -> Result<AccountCheck> {
        let engine = self.engine().await?;
        let account = account.trim().trim_start_matches('@');
        let did = if account.starts_with("did:") {
            account.to_owned()
        } else {
            engine.network().resolve_handle(account).await?
        };
        check(&engine, &did).await
    }

    /// The account that owns the vault `reference`, to compare before
    /// joining it.
    pub async fn check_vault_owner(&self, reference: String) -> Result<AccountCheck> {
        let engine = self.engine().await?;
        let vault = VaultRef::parse(reference.trim())?;
        check(&engine, vault.authority()).await
    }

    /// Pins `did`'s root key once the user has compared `fingerprint` (as
    /// [`Self::check_account`] showed it) with theirs. Fails, and pins
    /// nothing, if the account publishes a different key now.
    pub async fn confirm_account(&self, did: String, fingerprint: String) -> Result<()> {
        self.refuse_without_reauth("confirming an account").await?;
        let engine = self.engine().await?;
        engine.confirm_account(&anchor(&did, &fingerprint)?).await?;
        Ok(())
    }

    /// [`Self::confirm_account`] that needs `reauth`, a
    /// [`crate::ReauthScope::ConfirmAccount`] ticket, spent before anything
    /// is pinned.
    pub async fn confirm_account_with_reauth(
        &self,
        did: String,
        fingerprint: String,
        reauth: ReauthTicket,
    ) -> Result<()> {
        let engine = self
            .redeem_reauth(&reauth, dern_session::reauth::ReauthScope::ConfirmAccount)
            .await?;
        engine.confirm_account(&anchor(&did, &fingerprint)?).await?;
        Ok(())
    }

    /// [`Self::share_vault`] that needs `reauth`, a
    /// [`crate::ReauthScope::GrantOwner`] ticket, to grant the `owner`
    /// role; other roles need none, and a ticket passed with one is left
    /// unspent.
    pub async fn share_vault_with_reauth(
        &self,
        vault: String,
        did: String,
        role: String,
        expires_in: Option<u64>,
        reauth: Option<ReauthTicket>,
    ) -> Result<ShareInvite> {
        let parsed = Role::parse(&role)?;
        let engine = self.engine().await?;
        self.require_owner_grant_reauth(&engine, parsed, reauth.as_ref())?;
        let vault = VaultRef::parse(&vault)?;
        engine
            .share(&vault, &did, parsed, expiry(expires_in)?)
            .await?;
        invite(&engine, &vault).await
    }

    /// [`Self::share_item`] that needs `reauth`, a
    /// [`crate::ReauthScope::GrantOwner`] ticket, to grant the `owner`
    /// role, as [`Self::share_vault_with_reauth`] does.
    pub async fn share_item_with_reauth(
        &self,
        vault: String,
        name: String,
        did: String,
        role: String,
        expires_in: Option<u64>,
        reauth: Option<ReauthTicket>,
    ) -> Result<ShareInvite> {
        let parsed = Role::parse(&role)?;
        let engine = self.engine().await?;
        self.require_owner_grant_reauth(&engine, parsed, reauth.as_ref())?;
        let shared = engine
            .share_item(
                &VaultRef::parse(&vault)?,
                &name,
                &did,
                parsed,
                expiry(expires_in)?,
            )
            .await?;
        invite(&engine, &shared).await
    }

    /// Shares a vault with a confirmed account as `role` (`reader`,
    /// `writer` or `owner`), until `expires_in` seconds from now if given.
    /// Lowering an existing role rotates the vault's key.
    pub async fn share_vault(
        &self,
        vault: String,
        did: String,
        role: String,
        expires_in: Option<u64>,
    ) -> Result<ShareInvite> {
        let parsed = Role::parse(&role)?;
        if parsed == Role::Owner {
            self.refuse_without_reauth("granting the owner role")
                .await?;
        }
        let engine = self.engine().await?;
        let vault = VaultRef::parse(&vault)?;
        engine
            .share(&vault, &did, parsed, expiry(expires_in)?)
            .await?;
        invite(&engine, &vault).await
    }

    /// Shares one item with a confirmed account. The item moves into a
    /// vault of its own, shared with them, and a link takes its place.
    pub async fn share_item(
        &self,
        vault: String,
        name: String,
        did: String,
        role: String,
        expires_in: Option<u64>,
    ) -> Result<ShareInvite> {
        let parsed = Role::parse(&role)?;
        if parsed == Role::Owner {
            self.refuse_without_reauth("granting the owner role")
                .await?;
        }
        let engine = self.engine().await?;
        let shared = engine
            .share_item(
                &VaultRef::parse(&vault)?,
                &name,
                &did,
                parsed,
                expiry(expires_in)?,
            )
            .await?;
        invite(&engine, &shared).await
    }

    /// Joins a vault someone shared with this account. Its owner must be
    /// confirmed already, or `fingerprint` must be the one
    /// [`Self::check_vault_owner`] showed and the user compared.
    pub async fn join_vault(
        &self,
        reference: String,
        fingerprint: Option<String>,
    ) -> Result<VaultSummary> {
        let engine = self.engine().await?;
        let vault = VaultRef::parse(reference.trim())?;
        let authority = vault.authority().to_owned();
        let trust = match fingerprint {
            Some(fp) => Some(anchor(&authority, &fp)?),
            None if authority == engine.identity().did
                || engine.is_confirmed(&authority).await? =>
            {
                None
            }
            None => {
                return Err(DernError::new(
                    "compare the owner's fingerprint before joining",
                ));
            }
        };
        engine.join_vault(&vault, trust.as_ref()).await?;
        summary(&engine, &vault).await
    }

    /// A vault's members.
    pub async fn members(&self, vault: String) -> Result<Vec<MemberInfo>> {
        let engine = self.engine().await?;
        let view = engine.open_vault(&VaultRef::parse(&vault)?).await?;
        let expiries = view.log.expiries();
        let now = SystemClock.now();
        let me = engine.identity().did.clone();
        let mut out = Vec::new();
        for (did, role) in view.log.members() {
            let expires_at = expiries.get(&did).copied();
            out.push(MemberInfo {
                confirmed: did == me || engine.is_confirmed(&did).await?,
                me: did == me,
                role: role.as_str().to_owned(),
                expired: expires_at.is_some_and(|at| at <= now),
                expires_at,
                did,
            });
        }
        Ok(out)
    }

    /// Removes an account from a vault and rotates its key. Returns the new
    /// epoch. Items they could read are flagged for rotation at source.
    pub async fn unshare_vault(&self, vault: String, did: String) -> Result<u64> {
        let engine = self.engine().await?;
        Ok(engine.unshare(&VaultRef::parse(&vault)?, &did).await?)
    }

    /// Rotates a vault's key without changing its members. Returns the new
    /// epoch.
    pub async fn rotate_vault(&self, vault: String) -> Result<u64> {
        let engine = self.engine().await?;
        Ok(engine.rotate(&VaultRef::parse(&vault)?).await?)
    }

    /// Removes members whose time is up. Rotates the key if anyone was
    /// removed, or if a member's revoked device or replaced account key still
    /// opens the vault. Returns who was removed.
    pub async fn sweep_vault(&self, vault: String) -> Result<Vec<String>> {
        let engine = self.engine().await?;
        Ok(engine.sweep_auto(&VaultRef::parse(&vault)?).await?.removed)
    }
}

async fn check(engine: &MobileEngine, did: &str) -> Result<AccountCheck> {
    let confirmed = did == engine.identity().did || engine.is_confirmed(did).await?;
    let published = engine.published_anchor(did).await?;
    Ok(AccountCheck {
        did: did.to_owned(),
        fingerprint: published.fingerprint,
        confirmed,
    })
}

fn anchor(did: &str, fingerprint: &str) -> Result<TrustAnchor> {
    let compact: String = fingerprint.chars().filter(|c| !c.is_whitespace()).collect();
    Ok(TrustAnchor::parse(&format!("{}#{compact}", did.trim()))?)
}

fn expiry(expires_in: Option<u64>) -> Result<Option<u64>> {
    match expires_in {
        None => Ok(None),
        Some(0) => Err(DernError::new("an expiry must be in the future")),
        Some(secs) => Ok(Some(SystemClock.now().saturating_add(secs))),
    }
}

async fn invite(engine: &MobileEngine, vault: &VaultRef) -> Result<ShareInvite> {
    Ok(ShareInvite {
        reference: vault.to_string(),
        anchor: engine.trust_anchor().await?.to_string(),
    })
}

async fn summary(engine: &MobileEngine, vault: &VaultRef) -> Result<VaultSummary> {
    let view = engine.open_vault(vault).await?;
    Ok(crate::vault_summary(engine, vault, &view))
}

/// Reads a vault's members into a role for this account, for summaries.
pub(crate) fn my_role(engine: &MobileEngine, view: &dern_core::view::VaultView) -> String {
    view.log
        .members()
        .get(&engine.identity().did)
        .map_or_else(String::new, |r| r.as_str().to_owned())
}

impl DernClient {
    /// Spends `reauth` on a grant of the owner role by the account of
    /// `engine`, which then makes the grant; any other role needs no
    /// ticket.
    fn require_owner_grant_reauth(
        &self,
        engine: &MobileEngine,
        role: Role,
        reauth: Option<&ReauthTicket>,
    ) -> Result<()> {
        if role != Role::Owner {
            return Ok(());
        }
        let reauth = reauth
            .ok_or_else(|| DernError::new("granting the owner role needs re-authentication"))?;
        self.redeem_reauth_in(
            engine,
            reauth,
            dern_session::reauth::ReauthScope::GrantOwner,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fingerprints_may_be_grouped_or_upper_case() {
        let fp = "ab".repeat(32);
        let grouped = fp
            .as_bytes()
            .chunks(4)
            .map(|c| std::str::from_utf8(c).unwrap().to_ascii_uppercase())
            .collect::<Vec<_>>()
            .join(" ");
        let a = anchor("did:plc:abc", &grouped).unwrap();
        assert_eq!(a.fingerprint, fp);
        assert_eq!(a.did, "did:plc:abc");
    }

    #[test]
    fn bad_fingerprints_are_refused() {
        assert!(anchor("did:plc:abc", "1234").is_err());
        assert!(anchor("not-a-did", &"ab".repeat(32)).is_err());
    }

    #[test]
    fn expiries_are_in_the_future() {
        assert!(expiry(Some(0)).is_err());
        assert_eq!(expiry(None).unwrap(), None);
        assert!(expiry(Some(60)).unwrap().unwrap() > SystemClock.now());
    }
}
