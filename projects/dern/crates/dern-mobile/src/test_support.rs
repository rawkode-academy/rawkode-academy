//! Seams for this crate's integration tests, built only with the
//! `test-support` feature, which only the crate's own dev-dependency turns
//! on: no app build has them.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use crate::{DernClient, SetupListener, SponsorListener};

/// Runs just before a secret result is checked against the lock
/// generation.
pub type ReleaseHook = Arc<dyn Fn() -> Pin<Box<dyn Future<Output = ()> + Send>> + Send + Sync>;

impl DernClient {
    /// Installs (or, with `None`, removes) the hook that runs just before
    /// every secret result is checked against the lock generation, so a
    /// test can lock while the call is in flight.
    pub fn set_release_hook(&self, hook: Option<ReleaseHook>) {
        *self
            .release_hook
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = hook;
    }

    /// Sends this client's website-icon requests through `transport`, and
    /// empties its icon cache.
    pub fn set_icon_transport(&self, transport: Arc<dyn crate::IconTransport>) {
        self.icon_cache().set_transport(transport);
    }

    /// How many times the idle task of a client made with
    /// [`DernClient::with_session`] has woken; 0 for a legacy client.
    #[must_use]
    pub fn idle_task_turns(&self) -> u64 {
        self.session.as_ref().map_or(0, |session| {
            session
                .idle_task_turns
                .load(std::sync::atomic::Ordering::Relaxed)
        })
    }
}

/// Asks `listener` to approve a set-up pairing code the way device set-up
/// does.
pub async fn setup_approval(
    client: &DernClient,
    listener: Arc<dyn SetupListener>,
    code: String,
) -> bool {
    let generation = client.lock_generation();
    client
        .wait_for_approval(generation, move || listener.approve_pairing_code(code))
        .await
}

/// Asks `listener` to approve a new device the way an add-device session
/// that started now does.
pub async fn sponsor_approval(
    client: &DernClient,
    listener: Arc<dyn SponsorListener>,
    code: String,
) -> bool {
    let generation = client.lock_generation();
    client
        .wait_for_approval(generation, move || {
            listener.approve("new device".into(), "full".into(), code)
        })
        .await
}
