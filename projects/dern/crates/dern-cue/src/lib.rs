//! CUE for Dern: typed items, interpolation and the local working copy.
//!
//! * [`CueEvaluator`] implements [`dern_core::schema::Evaluator`] using
//!   rscue, a pure-Rust CUE evaluator, over a read-only in-memory file
//!   system. Vault modules and item values are evaluated purely in memory;
//!   zero plaintext secrets ever touch disk, and no registry is contacted.
//! * [`core_types`] are the optional built-in types (`#Login`, `#Passport`,
//!   `#CreditCard`, ...) that `dern init` can add to a vault.
//! * [`Workspace`] is the local working copy of every vault's config module,
//!   synced with `dern pull` and `dern push`.

mod backend;
pub mod core_types;
mod evaluator;
#[cfg(test)]
mod golden_tests;
pub mod type_meta;
mod workspace;

pub use evaluator::{CueEvaluator, EvaluateOptions};
pub use type_meta::{CueFieldMeta, CueTypeMeta, FieldTier, parse_types};
pub use workspace::{PullOutcome, PushOutcome, Workspace};

/// CUE package every vault's config module uses.
pub const PACKAGE: &str = "vault";
