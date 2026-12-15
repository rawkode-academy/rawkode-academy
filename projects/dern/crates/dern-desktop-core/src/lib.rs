//! The desktop client's backend, with no UI toolkit.
//!
//! It holds everything the desktop app does with keys and vaults: the
//! keyring and its protectors, one engine per account, items, history,
//! attachments, the CUE studio, devices and pairing, sharing, Watchtower,
//! the generator, import and backups, sign-in and onboarding, and the
//! Authorization Host queue. No type in its API comes from a UI toolkit, so
//! the Tauri app links it in process and the agent can host it for the GPUI
//! client.
//!
//! Every vault key, device key, passphrase and secret value stays in this
//! crate. What crosses to a UI is a DTO from [`state`], with secret fields
//! masked unless one is revealed on request.

pub mod attempts;
pub mod backend;
pub mod clipboard;
pub mod clock;
pub mod commands;
pub mod state;

use std::path::PathBuf;
use std::sync::Arc;

use backend::DesktopBackend;
use commands::AppState;

/// Resolves the default Dern home directory (`DERN_HOME` or `$HOME/.dern`).
#[must_use]
pub fn default_dern_home() -> PathBuf {
    if let Some(h) = std::env::var_os("DERN_HOME").filter(|v| !v.is_empty()) {
        return PathBuf::from(h);
    }
    if let Some(home) = std::env::var_os("HOME").filter(|v| !v.is_empty()) {
        return PathBuf::from(home).join(".dern");
    }
    PathBuf::from(".dern")
}

/// Builds a production [`AppState`] rooted at `home`.
#[must_use]
pub fn build_app_state(home: PathBuf) -> AppState {
    AppState::new(Arc::new(DesktopBackend::new(home)))
}
