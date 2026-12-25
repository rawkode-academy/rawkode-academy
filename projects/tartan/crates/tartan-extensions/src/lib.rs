//! Runs Tartan extensions.
//!
//! An extension is a WebAssembly component of the `tartan:ext@0.2.0` world (`wit/tartan.wit`),
//! packaged with a manifest (`tartan.json`) and SQL migrations. [`ExtensionRuntime`] compiles
//! components and calls their exports, one fresh instance per call, each with its own fuel,
//! memory and time limits. The host side of the world is backed by:
//!
//! - an [`SqlBackend`]: the installation's own SQLite database. Statements from the extension pass
//!   a guard that keeps them off the host's `_tartan_*` tables and refuses `ATTACH` and `PRAGMA`;
//!   render and context calls may only read;
//! - the installation's configuration, a clock, randomness and ULIDs;
//! - a [`ToolCaller`] for calls to other installations' tools, which the caller checks against
//!   the manifest's `permissions.calls`;
//! - a [`GitAccess`] for reading and moving the repository's branches and pushing them to other
//!   Git hosts, as the manifest's `permissions.git` allows;
//! - an effects buffer: events the call emits, timers it sets and branch updates it requests are
//!   returned with its result, so the caller applies them only when the call succeeds.
//!
//! [`contributions`] holds the host's slot catalogue and checks the pages, slot contributions,
//! actions and commands a manifest's `contributes` declares. [`files`] does the same for the files
//! an extension keeps in the forge's bucket.

mod bindings;
pub mod contributions;
pub mod files;
mod held;
mod host_state;
mod migrations;
mod package;
mod reads;
mod runtime;
mod sql;
mod statements;

pub use crate::bindings::builds::{
    Input as BuildInput, Pipeline as BuildPipeline, PipelineInputs as BuildInputs,
};
pub use crate::bindings::git::{
    ApproveRequest as GitApproval, Commit as GitCommit, CommitList as GitCommitList,
    CommitQuery as GitCommitQuery, FetchRequest as GitFetch, PathList as GitChangedPaths,
    PushMode as GitPushMode, PushRequest as GitPush, Strategy as GitStrategy, TagRequest as GitTag,
    UpdateRequest as GitUpdate,
};
pub use crate::bindings::statements::Signer as StatementSigner;
pub use crate::bindings::types::{
    Actor, ActorKind, EntityRef, Error as ExtensionError, Event, GateDecision, InstallMode,
    SlotContext, Verdict,
};
pub use crate::contributions::{Contributes, Right, SLOT_CATALOGUE};
pub use crate::held::{FALLBACK_PERMISSION, Held};
pub use crate::host_state::BuildStart;
pub use crate::host_state::{CallKind, Effect};
pub use crate::migrations::apply_migrations;
pub use crate::package::{
    AccessPermission, BuildPermission, COMPONENT_FILE, Egress, ExtensionPackage, GatePoint,
    GitPermission, Manifest, ManifestLimits, PackageError, Permissions, StatementPermission,
    Storage, StorageScope, Subscription,
};
pub use crate::reads::ReadContract;
pub use crate::runtime::{
    CallEntry, CallEnvironment, CallLimits, CallOutcome, ExtensionComponent, ExtensionRuntime,
};
pub use crate::sql::{
    Against, BuildAccess, GitAccess, SqlBackend, SqlRows, SqlValue, ToolCaller, check_statement,
    validate_migration_script,
};
pub use crate::statements::StatementVerifier;

/// The extension API this host implements.
pub const EXTENSION_API: &str = "tartan:ext@0.2.0";
