//! Security policy every Dern client shares.
//!
//! The same rules used to live in Dart, Kotlin, Swift and the Tauri backend,
//! and they drifted. This crate holds one copy: the session clock and its
//! deadlines, lock reasons and the lock generation, the wrong-secret
//! attempt limiter, clipboard policy, re-authentication ticket scopes and the presence keys that prove them,
//! secret-field classification, attachment file names, the website-icon
//! host policy and fetch steps, the autofill release rule, the trusted
//! browsers and passkey caller origins, and Watchtower's breach-check
//! default. `dern-mobile` (Android and
//! iOS) and the desktop core enforce it; every client displays what it
//! returns.
//!
//! It is sans-IO: no network, no file IO, no async runtime and no `UniFFI`.
//! Persistence goes through small traits the facade implements, and time
//! through [`clock::Clock`], with [`clock::ManualClock`] for tests.

pub mod attempts;
pub mod autofill;
pub mod browsers;
pub mod clipboard;
pub mod clock;
pub mod fields;
pub mod files;
pub mod generation;
pub mod icons;
pub mod policy;
pub mod presence;
pub mod reason;
pub mod reauth;
pub mod watchtower;

pub use clock::{Clock, ManualClock, Moment, SystemClock};
pub use generation::{Generation, Guard, Locked};
pub use policy::{Decision, SessionPolicy, SessionState, UnlockOrigin};
pub use reason::LockReason;
