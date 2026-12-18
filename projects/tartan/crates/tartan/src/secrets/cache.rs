//! A credential cache shared by the cloud secret backends: one refresh at a time, renewed a
//! minute before the credential expires.

use std::future::Future;
use std::time::{Duration, Instant};

use anyhow::Result;
use tokio::sync::Mutex;

/// How long before expiry a cached credential is renewed.
const RENEW_BEFORE: Duration = Duration::from_secs(60);

/// A credential and when it expires.
#[derive(Debug)]
pub(crate) struct CredentialCache<T> {
    slot: Mutex<Option<(T, Instant)>>,
}

impl<T: Clone> CredentialCache<T> {
    pub(crate) fn new() -> Self {
        Self {
            slot: Mutex::new(None),
        }
    }

    /// Returns the cached credential, or calls `fetch` for a new one and its lifetime.
    pub(crate) async fn get<F, Fut>(&self, fetch: F) -> Result<T>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<(T, Duration)>>,
    {
        let mut slot = self.slot.lock().await;
        if let Some((credential, expires)) = slot.as_ref()
            && Instant::now() + RENEW_BEFORE < *expires
        {
            return Ok(credential.clone());
        }
        let (credential, lifetime) = fetch().await?;
        *slot = Some((credential.clone(), Instant::now() + lifetime));
        Ok(credential)
    }

    /// Forgets the cached credential, so the next [`get`](Self::get) fetches a new one.
    pub(crate) async fn clear(&self) {
        *self.slot.lock().await = None;
    }
}
