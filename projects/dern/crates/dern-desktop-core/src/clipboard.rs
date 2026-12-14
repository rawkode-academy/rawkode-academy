//! The desktop clipboard, on `dern-session`'s clipboard policy.
//!
//! The kind of value decides whether a copy is sensitive. A sensitive copy
//! is marked concealed for the OS, wiped after
//! [`SENSITIVE_CLIPBOARD_TTL_SECS`] measured on the boot clock, on every lock
//! and on quit, and only while the clipboard still holds it: the digest
//! guard leaves alone anything the user copied since. The digest is keyed
//! with a key made fresh in each process and never leaves memory.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use dern_agent::{ClipboardBackend, ClockSource, SystemClipboardBackend};
use dern_session::clipboard::{
    ClipboardKind, ClipboardPolicy, ClipboardRecord, DigestKey, Ownership,
    SENSITIVE_CLIPBOARD_TTL_SECS,
};
use rand::RngCore as _;
use rand::rngs::OsRng;
use zeroize::Zeroizing;

use crate::clock::moment;
use crate::state::{ClipboardStatusDto, Result};

/// The clipboard the desktop backend writes secrets through.
pub struct DesktopClipboard {
    inner: Arc<Inner>,
}

struct Inner {
    backend: Arc<dyn ClipboardBackend>,
    clock: Arc<dyn ClockSource>,
    key: DigestKey,
    state: Mutex<ClipState>,
}

#[derive(Default)]
struct ClipState {
    /// Counts writes, so a status can tell one copy from the next.
    generation: u64,
    /// The live sensitive clip, if any.
    record: Option<ClipboardRecord>,
}

impl DesktopClipboard {
    /// A clipboard over `backend`, timed by `clock`.
    #[must_use]
    pub fn new(backend: Arc<dyn ClipboardBackend>, clock: Arc<dyn ClockSource>) -> Self {
        let mut bytes = Zeroizing::new([0u8; 32]);
        OsRng.fill_bytes(bytes.as_mut());
        Self {
            inner: Arc::new(Inner {
                backend,
                clock,
                key: DigestKey::from_random_bytes(*bytes),
                state: Mutex::new(ClipState::default()),
            }),
        }
    }

    /// A clipboard over the system clipboard.
    #[must_use]
    pub fn system(clock: Arc<dyn ClockSource>) -> Self {
        Self::new(Arc::new(SystemClipboardBackend), clock)
    }

    /// Copies `value`, a value of `kind`. A sensitive copy is concealed and
    /// timed; any other copy replaces a live sensitive clip, which is then no
    /// longer Dern's to wipe.
    pub fn copy(&self, kind: ClipboardKind, value: &[u8]) -> Result<ClipboardStatusDto> {
        let write = ClipboardPolicy.write_for(kind);
        let mut state = self.inner.state();
        self.inner.backend.write(value, write.sensitive)?;
        state.generation = state.generation.saturating_add(1);
        state.record = write.sensitive.then(|| {
            ClipboardRecord::new(&self.inner.key, value, None, moment(&*self.inner.clock))
        });
        let generation = state.generation;
        drop(state);
        if write.sensitive {
            self.schedule_expiry(generation);
        }
        Ok(self.status())
    }

    /// Wipes a sensitive clip whose deadline has passed. The session timer
    /// calls it every tick; a copy also schedules it, so a backend whose
    /// timer is not running still wipes.
    pub fn expire(&self) -> Result<()> {
        self.inner.expire()
    }

    /// Wipes a live sensitive clip now, unless the user has replaced it.
    /// Every lock and quit calls it.
    pub fn wipe_now(&self) -> Result<()> {
        self.inner.wipe_now()
    }

    /// The clipboard's state for the UI.
    #[must_use]
    pub fn status(&self) -> ClipboardStatusDto {
        let now = moment(&*self.inner.clock);
        let state = self.inner.state();
        let remaining_secs =
            state
                .record
                .as_ref()
                .map_or(0, |record| match (record.deadline().boot, now.boot) {
                    (Some(deadline), Some(boot)) => deadline.saturating_sub(boot),
                    _ => 0,
                });
        ClipboardStatusDto {
            active: state.record.is_some(),
            remaining_secs,
            generation: state.generation,
        }
    }

    /// Runs the timed wipe once the TTL has passed, if a runtime is there to
    /// run it. The wipe checks the deadline itself, so an early wake does
    /// nothing.
    fn schedule_expiry(&self, generation: u64) {
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let inner: Weak<Inner> = Arc::downgrade(&self.inner);
        runtime.spawn(async move {
            tokio::time::sleep(Duration::from_secs(SENSITIVE_CLIPBOARD_TTL_SECS)).await;
            if let Some(inner) = inner.upgrade()
                && inner.state().generation == generation
            {
                let _ = inner.expire();
            }
        });
    }
}

impl Inner {
    fn state(&self) -> MutexGuard<'_, ClipState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn ownership(&self, record: &ClipboardRecord) -> Ownership {
        // A clipboard that cannot be read gives `None`, and the policy then
        // wipes: an unknown owner is treated as Dern.
        let current = self.backend.read().ok().flatten();
        record.ownership_of(&self.key, current.as_deref().map(Vec::as_slice))
    }

    fn expire(&self) -> Result<()> {
        let mut state = self.state();
        let now = moment(&*self.clock);
        let Some(record) = state.record.as_ref().filter(|record| record.is_due(now)) else {
            return Ok(());
        };
        let clear = record.should_clear(self.ownership(record), now);
        state.record = None;
        if clear {
            self.backend.clear()?;
        }
        Ok(())
    }

    fn wipe_now(&self) -> Result<()> {
        let mut state = self.state();
        let Some(record) = state.record.take() else {
            return Ok(());
        };
        if ClipboardRecord::should_clear_now(self.ownership(&record)) {
            self.backend.clear()?;
        }
        Ok(())
    }
}

impl Drop for DesktopClipboard {
    /// The backend is going away, as on quit: a live secret goes with it.
    fn drop(&mut self) {
        let _ = self.inner.wipe_now();
    }
}

#[cfg(test)]
mod tests {
    use dern_agent::{ManualClockSource, MockClipboardBackend};

    use super::*;

    fn clipboard() -> (
        DesktopClipboard,
        Arc<MockClipboardBackend>,
        Arc<ManualClockSource>,
    ) {
        let backend = Arc::new(MockClipboardBackend::new());
        let clock = Arc::new(ManualClockSource::new(1_700_000_000));
        let clipboard = DesktopClipboard::new(
            Arc::clone(&backend) as Arc<dyn ClipboardBackend>,
            Arc::clone(&clock) as Arc<dyn ClockSource>,
        );
        (clipboard, backend, clock)
    }

    #[test]
    fn a_secret_is_concealed_and_wiped_after_the_shared_ttl() {
        let (clipboard, backend, clock) = clipboard();
        let status = clipboard
            .copy(ClipboardKind::SecretField, b"hunter2")
            .unwrap();
        assert!(status.active);
        assert_eq!(status.remaining_secs, SENSITIVE_CLIPBOARD_TTL_SECS);
        assert_eq!(backend.writes(), vec![(b"hunter2".to_vec(), true)]);

        clock.advance(Duration::from_secs(SENSITIVE_CLIPBOARD_TTL_SECS - 1));
        clipboard.expire().unwrap();
        assert_eq!(backend.current().as_deref(), Some(&b"hunter2"[..]));

        clock.advance(Duration::from_secs(1));
        clipboard.expire().unwrap();
        assert_eq!(backend.current(), None);
        assert!(!clipboard.status().active);
    }

    #[test]
    fn a_public_value_is_not_concealed_or_timed() {
        let (clipboard, backend, clock) = clipboard();
        let status = clipboard
            .copy(ClipboardKind::PublicField, b"alice")
            .unwrap();
        assert!(!status.active);
        assert_eq!(backend.writes(), vec![(b"alice".to_vec(), false)]);
        clock.advance(Duration::from_secs(SENSITIVE_CLIPBOARD_TTL_SECS));
        clipboard.expire().unwrap();
        clipboard.wipe_now().unwrap();
        assert_eq!(backend.current().as_deref(), Some(&b"alice"[..]));
    }

    #[test]
    fn the_digest_guard_leaves_a_later_copy_alone() {
        let (clipboard, backend, clock) = clipboard();
        clipboard.copy(ClipboardKind::TotpCode, b"123456").unwrap();
        backend.simulate_external_copy(b"the user's own text");
        clipboard.wipe_now().unwrap();
        assert_eq!(
            backend.current().as_deref(),
            Some(&b"the user's own text"[..])
        );

        clipboard.copy(ClipboardKind::TotpCode, b"654321").unwrap();
        backend.simulate_external_copy(b"something else");
        clock.advance(Duration::from_secs(SENSITIVE_CLIPBOARD_TTL_SECS));
        clipboard.expire().unwrap();
        assert_eq!(backend.current().as_deref(), Some(&b"something else"[..]));
        assert_eq!(backend.clear_count(), 0);
    }

    #[test]
    fn an_unreadable_clipboard_is_wiped() {
        let (clipboard, backend, _clock) = clipboard();
        backend.set_read_supported(false);
        clipboard
            .copy(ClipboardKind::GeneratedSecret, b"generated")
            .unwrap();
        clipboard.wipe_now().unwrap();
        assert_eq!(backend.current(), None);
    }

    #[test]
    fn dropping_the_clipboard_wipes_a_live_secret() {
        let (clipboard, backend, _clock) = clipboard();
        clipboard
            .copy(ClipboardKind::SecretField, b"on its way out")
            .unwrap();
        drop(clipboard);
        assert_eq!(backend.current(), None);
    }
}
