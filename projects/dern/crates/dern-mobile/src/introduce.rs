//! Confirming another account by comparing a six-digit code with them
//! ([`dern_core::introduction`]), in place of their 64-digit fingerprint.

use std::sync::Arc;

use async_trait::async_trait;
use dern_pairing::{IntroductionHooks, IntroductionTiming, drive_introduction};

use crate::{DernClient, DernError, MobileEngine, ReauthTicket, Result};

/// What the app shows while it confirms another account with a code.
/// Called from Rust's threads.
#[uniffi::export(with_foreign)]
pub trait IntroductionListener: Send + Sync {
    /// The exchange is waiting for `other` to start theirs, naming this
    /// account.
    fn waiting(&self, other: String);
    /// Show `code`. Block until the user has compared it with the code on
    /// the other person's screen; return whether it matches. Called on a
    /// thread that may block.
    fn approve(&self, code: String) -> bool;
}

pub(crate) struct PhoneIntroduction<'a> {
    pub(crate) client: &'a DernClient,
    /// The lock generation when the exchange started.
    pub(crate) generation: u64,
    pub(crate) engine: &'a Arc<MobileEngine>,
    pub(crate) listener: Arc<dyn IntroductionListener>,
}

#[async_trait]
impl IntroductionHooks for PhoneIntroduction<'_> {
    async fn waiting(&self, other: &str) {
        self.listener.waiting(other.to_owned());
    }

    async fn approve(&self, code: &str) -> bool {
        let guard = self.client.unlocked_guard().await;
        let unlocked = self.client.unlocked_since(self.generation)
            && guard
                .as_ref()
                .is_some_and(|u| Arc::ptr_eq(&u.engine, self.engine));
        drop(guard);
        if !unlocked {
            return false;
        }
        let listener = Arc::clone(&self.listener);
        let code = code.to_owned();
        // A lock while the code is on screen refuses it, and an approval
        // tapped after the app locked does not count.
        self.client
            .wait_for_approval(self.generation, move || listener.approve(code))
            .await
    }
}

#[uniffi::export(async_runtime = "tokio")]
impl DernClient {
    /// Confirms `account` (a DID or handle) by comparing a six-digit code
    /// with its owner, who runs the same exchange naming this account
    /// (`dern contacts verify` or this screen). Needs `reauth`, a
    /// [`crate::ReauthScope::ConfirmAccount`] ticket, spent before the
    /// exchange starts. Pins the account only if the user says the codes
    /// match; returns its DID.
    pub async fn confirm_account_with_code(
        &self,
        account: String,
        reauth: ReauthTicket,
        listener: Arc<dyn IntroductionListener>,
    ) -> Result<String> {
        let generation = self.lock_generation();
        let engine = self
            .redeem_reauth(&reauth, dern_session::reauth::ReauthScope::ConfirmAccount)
            .await?;
        let account = account.trim();
        let did = if account.starts_with("did:") {
            account.to_owned()
        } else {
            dern_core::ports::Directory::resolve_handle(engine.network(), account).await?
        };
        let peers = engine.introduction_peers(&did).await?;
        let anchor = drive_introduction(
            engine.network(),
            peers,
            &PhoneIntroduction {
                client: self,
                generation,
                engine: &engine,
                listener,
            },
            IntroductionTiming::default(),
        )
        .await
        .map_err(DernError::from)?;
        if !self.unlocked_since(generation) {
            return Err(DernError::new(
                "Dern locked before the account was confirmed",
            ));
        }
        engine.confirm_account(&anchor).await?;
        Ok(anchor.did)
    }
}
