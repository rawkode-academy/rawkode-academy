//! CUE for Kist: typed items, interpolation and the local working copy.
//!
//! * [`CueEvaluator`] implements [`kist_core::schema::Evaluator`] with
//!   cuengine (CUE's Go evaluator over FFI). Item values are written only to a
//!   private, memory-backed sandbox for the duration of one evaluation.
//! * [`core_types`] are the optional built-in types (`#Login`, `#Passport`,
//!   `#CreditCard`, ...) that `kist init` can add to a vault.
//! * [`Workspace`] is the local working copy of every vault's config module,
//!   synced with `kist pull` and `kist push`.

pub mod core_types;
mod evaluator;
mod workspace;

pub use evaluator::CueEvaluator;
pub use workspace::{PullOutcome, PushOutcome, Workspace};

/// CUE package every vault's config module uses.
pub const PACKAGE: &str = "vault";
