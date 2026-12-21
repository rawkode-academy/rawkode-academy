//! Reading, writing and granting access to identity spaces
//! ([`crate::identity`]).

use std::collections::BTreeSet;

use super::Engine;
use crate::cert::{AccountRecords, VerifiedAccount};
use crate::identity::{self, IdentityCommit};
use crate::keys::DeviceKind;
use crate::ports::{Clock, Directory, Network, PinStore, RollbackStore, TrustStore};
use crate::{Error, Result};

/// How many times an identity change is retried when another device of the
/// account wrote the next head first.
const PUBLISH_ATTEMPTS: usize = 5;

/// What [`Engine::reconcile_identity_readers`] changed.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ReaderReconciliation {
    /// Accounts newly let read this account's identity.
    pub granted: BTreeSet<String>,
    /// Accounts no longer let read it.
    pub removed: BTreeSet<String>,
    /// Why nothing changed, when a source could not be read in full.
    pub incomplete: Option<String>,
}

/// Fetches `did`'s identity space and checks it against what `trust`
/// remembers. Commits nothing.
pub(super) async fn check_identity_in<N: Directory, T: PinStore + RollbackStore>(
    net: &N,
    trust: &T,
    did: &str,
) -> Result<IdentityCommit> {
    let served = net.identity_records(did).await?;
    let marker = trust.identity_head(did).await?;
    let pinned = trust.pinned_root(did).await?;
    let remembered = trust.revocations(did).await?;
    identity::check(did, &served, marker, pinned.as_ref(), &remembered)
}

impl<N: Network, T: TrustStore, C: Clock> Engine<N, T, C> {
    /// Fetches and verifies an account's identity against its pinned root,
    /// if any, and this device's marker and remembered revocations, then
    /// commits the result in one step: a verified rotation moves the pin,
    /// new revocations are remembered, and the marker and cache advance.
    /// Never pins an unpinned account: an account becomes trusted only
    /// through [`Self::confirm_account`] or [`Self::join_vault`]. Any failure
    /// to read the identity space leaves the account unverifiable.
    pub async fn verified_account(&self, did: &str) -> Result<VerifiedAccount> {
        let commit = check_identity_in(&self.net, &self.trust, did).await?;
        self.trust.commit_identity(did, &commit).await?;
        Ok(commit.account)
    }

    /// The identity records the newest head of `did` covers, verified and
    /// committed as [`Self::verified_account`] does.
    pub async fn account_records(&self, did: &str) -> Result<AccountRecords> {
        Ok(self.identity_of(did).await?.records)
    }

    /// The identity records the newest head of `did` covers, verified.
    pub(super) async fn identity_of(&self, did: &str) -> Result<IdentityCommit> {
        let commit = check_identity_in(&self.net, &self.trust, did).await?;
        self.trust.commit_identity(did, &commit).await?;
        Ok(commit)
    }

    /// Changes this account's identity: `change` turns the records the
    /// newest head covers into the records the next head covers. Writes the
    /// new records, then the head, create-only; if another device wrote that
    /// head first, starts again from what it wrote. Records the new head no
    /// longer covers are deleted afterwards. Only a full device that counts
    /// in the result can sign the head, so readers refuse anything else.
    pub(super) async fn publish_identity<F>(&self, change: F) -> Result<VerifiedAccount>
    where
        F: Fn(AccountRecords) -> Result<AccountRecords> + Send + Sync,
    {
        if self.me.kind != DeviceKind::Full {
            return Err(Error::NotAuthorized(
                "only full devices can change the account's identity".into(),
            ));
        }
        let did = &self.me.did;
        for attempt in 1..=PUBLISH_ATTEMPTS {
            let served = self.net.identity_records(did).await?;
            let marker = self.trust.identity_head(did).await?;
            let state = identity::writer_state(did, &served, marker)?;
            let covered = identity::raws(did, &state.records);
            let next = change(state.records)?;
            let wanted = identity::raws(did, &next);
            for raw in &wanted {
                if !served
                    .iter()
                    .any(|s| s.collection == raw.collection && s.rkey == raw.rkey)
                {
                    self.net.put_identity_record(raw).await?;
                }
            }
            let head = identity::sign_head(
                did,
                state.head,
                &next,
                &self.me.device.id(),
                self.me.device.signer(),
                self.clock.now(),
            );
            match self.net.create_identity_record(&head.raw()).await {
                Ok(()) => {
                    // Superseded records are dead weight once the head no
                    // longer lists them. A failed delete only leaves one.
                    // A record no head covers yet is left alone: another
                    // device writes its records before its head, and a head
                    // that covers a deleted record would make the account
                    // unverifiable for good.
                    for stale in covered.iter().filter(|s| {
                        !wanted
                            .iter()
                            .any(|w| w.collection == s.collection && w.rkey == s.rkey)
                    }) {
                        let _ = self
                            .net
                            .delete_identity_record(&stale.collection, &stale.rkey)
                            .await;
                    }
                    return self.verified_account(did).await;
                }
                Err(Error::Port {
                    port: "conflict", ..
                }) if attempt < PUBLISH_ATTEMPTS => {}
                Err(e) => return Err(e),
            }
        }
        Err(Error::port(
            "conflict",
            "another device keeps changing the account's identity",
        ))
    }

    /// Lets `dids` read this account's identity, so they can verify it.
    /// Idempotent. Only full devices manage who may read.
    pub async fn share_identity_with(&self, dids: &BTreeSet<String>) -> Result<()> {
        if self.me.kind != DeviceKind::Full {
            return Ok(());
        }
        let new: BTreeSet<String> = {
            let granted = self.granted.lock().expect("lock");
            dids.iter()
                .filter(|d| **d != self.me.did && !granted.contains(*d))
                .cloned()
                .collect()
        };
        if new.is_empty() {
            return Ok(());
        }
        self.net.grant_identity_readers(&new).await?;
        self.granted.lock().expect("lock").extend(new);
        Ok(())
    }

    /// Sets who may read this account's identity to exactly the accounts
    /// that need it: every member of every vault this account belongs to,
    /// and its confirmed contacts. Changes nothing, and says why, unless the
    /// contacts, the vault list and every vault on it were all read in full
    /// just now: a source that could not be read only ever removes access,
    /// so it must not decide anything.
    pub async fn reconcile_identity_readers(&self) -> Result<ReaderReconciliation> {
        let mut out = ReaderReconciliation::default();
        if self.me.kind != DeviceKind::Full {
            out.incomplete = Some("only full devices manage who may read".into());
            return Ok(out);
        }
        match self.identity_sources().await {
            Ok(mut wanted) => {
                wanted.remove(&self.me.did);
                let current = self.net.identity_readers().await?;
                out.granted = wanted.difference(&current).cloned().collect();
                out.removed = current.difference(&wanted).cloned().collect();
                if !out.granted.is_empty() {
                    self.net.grant_identity_readers(&out.granted).await?;
                }
                if !out.removed.is_empty() {
                    self.net.revoke_identity_readers(&out.removed).await?;
                }
                *self.granted.lock().expect("lock") = wanted;
            }
            Err(e) => out.incomplete = Some(e.to_string()),
        }
        Ok(out)
    }

    /// Everyone who should read this account's identity, from a complete
    /// fresh read of every source, or an error.
    async fn identity_sources(&self) -> Result<BTreeSet<String>> {
        let mut wanted = BTreeSet::new();
        let personal = Self::personal_vault(&self.me.did)?;
        let mut vaults = self.list_vaults().await?;
        if !vaults.contains(&personal) {
            vaults.push(personal.clone());
        }
        for vault in vaults {
            let view = self.open_for_rotation(&vault).await?;
            if !view.unsynced.is_empty() {
                return Err(Error::port(
                    "network",
                    format!("{vault} could not be read in full"),
                ));
            }
            wanted.extend(view.log.members().into_keys());
            if vault == personal
                && let Some(contacts) = view.contacts_item()
            {
                wanted.extend(contacts.plaintext.fields.keys().cloned());
            }
        }
        Ok(wanted)
    }
}
