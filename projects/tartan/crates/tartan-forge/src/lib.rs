//! Tartan's actors.
//!
//! Each tier of the forge is an actor type with its own SQLite database:
//!
//! - [`Forge`], one per forge: the root group, placements and event subscribers;
//! - [`Group`], one per group, the root included: its child groups and repositories;
//! - [`Repo`], one per repository: the repository's forge state and the events of its refs;
//! - [`Subscriber`], one per subscription: the events it has received;
//! - [`Identity`], one per forge: people, sessions, access tokens and signature records.
//!
//! Every state change appends an [`Envelope`] to the changing actor's event log in the same
//! transaction. An outbox in each actor then delivers the events matching each subscriber's
//! [`EventPattern`], in order and at least once. Git hosting itself is delegated to a
//! [`GitHost`], walgit in production.

mod actors;
mod clients;
mod clock;
mod envelope;
mod event_log;
mod event_pattern;
mod extensions;
mod git_objects;
mod outbox;
pub mod proof_cache;
mod rollup;
mod services;
mod slug;
mod sql;
mod ui_check;
mod walgit;

pub use crate::actors::Destroy;
pub use crate::actors::extension::{
    Act, Badges, CallReply, CallTool, Caller, CallerKind, DeliverEvents, Disable, Extension,
    InstallationSpec, Render, ViewContext, ViewEntity,
};
pub use crate::actors::forge::{
    Forge, ListPackages, ListRecipients, ListSubscribers, Migrate, MigrationPending,
    MigrationReport, PackageInfo, PackageQuery, Placement, PublishPackage, Recipient,
    RegisterSubscriber, RootGroup, RootGroupInfo, SetPlacement, SubscribeInstallation,
    SubscriberSpec, valid_placement_target,
};
pub use crate::actors::group::{
    CloseGroup, CreateChild, CreateChildReply, DeleteChild, DeleteChildReply, ForgetLocation,
    GitLocation, Group, GroupStatus, GroupStatusQuery, ListChildren, NodeInfo, NodeKind,
    ResolveChild, ResolveLocation,
};
pub use crate::actors::identity::Identity;
pub use crate::actors::inbox::{Inbox, ListNotifications, MarkRead, Notification, UnreadCount};
pub use crate::actors::installations::{
    InstallationInfo, InstallationQuery, ListInstallations, ProjectRef,
};
#[cfg(feature = "legacy-org-seed")]
pub use crate::actors::legacy::LegacySeed;
pub use crate::actors::projects::{ListProjects, ProjectInfo, ProjectQuery};
pub use crate::actors::repo::{DeleteRepo, RecordRefEvents, Repo, RepoStatus, RepoStatusQuery};
pub use crate::actors::revisions::{ChangeRevisions, Revision, is_change_id};
pub use crate::actors::signing::{
    BranchSignatures, ConfigStatus, ConfigStatusQuery, ProofReferenced, RecheckOutcome,
    RecheckSignature, RefSignatures, SignatureQuery, SignatureView, Verify, VerifySchedules,
};
pub use crate::actors::subscriber::{Received, ReceivedEvent, Subscriber};
pub use crate::clients::{
    extension_handle, forge_handle, group_handle, identity_handle, inbox_handle, repo_handle,
    subscriber_handle,
};
pub use crate::clock::{Clock, SystemClock, real_time_ms};
pub use crate::envelope::Envelope;
pub use crate::event_log::{ReadEvents, ReadRecentEvents};
pub use crate::event_pattern::{EventPattern, EventPatternError};
pub use crate::extensions::{Extensions, Loaded, RegisterError, register_package};
pub use crate::git_objects::{
    ConflictPath, ConflictTerm, Conflicts, GIT_CACHE_MAX_BYTES, GitCache, JjCommit, MemoryObjects,
    ObjectKind, ObjectNotServed, RawObject, SearchLimits, SearchMatch, SearchResult, WALK_LIMIT,
    Walk,
};
pub use crate::outbox::{Flush, FlushTree};
pub use crate::rollup::{PushOpenIssues, ReportOpenIssues};
pub use crate::services::{
    BrowseReply, GitHost, IdentityLimits, Services, git_host_browse, git_host_conflicts,
    git_host_forwarding_token, git_host_jj_commits, git_host_search, git_host_url,
    install_services,
};
pub use crate::slug::{NodePath, NodePathError, PATH_MAX, Slug, SlugError};
pub use crate::ui_check::{check_action_result, check_document, check_person_nodes, safe_link};
pub use crate::walgit::{RefEvent, WalgitClient, verify_signature};

use std::time::Duration;

use rivetkit::{ActorConfig, Registry};

/// How long an actor stays awake after its last call when `TARTAN_ACTOR_SLEEP_SECS` is unset.
///
/// rivetkit's own default is 30 s. Each wake runs an actor's `create` again (its schema, then
/// `on_start`'s outbox and reconcile work) and starts with an empty page cache, so every read
/// fetches pages from the engine again. With 30 s, nearly every page view after a pause woke
/// each actor it touched; a forge's actors are few, so keeping them for a quarter of an hour
/// costs little memory.
pub const DEFAULT_ACTOR_SLEEP: Duration = Duration::from_secs(15 * 60);

/// The idle time before an actor sleeps: `TARTAN_ACTOR_SLEEP_SECS` if it is a whole number of
/// seconds, else [`DEFAULT_ACTOR_SLEEP`].
pub fn actor_sleep_timeout() -> Duration {
    std::env::var("TARTAN_ACTOR_SLEEP_SECS")
        .ok()
        .and_then(|value| value.trim().parse::<u64>().ok())
        .map_or(DEFAULT_ACTOR_SLEEP, Duration::from_secs)
}

/// Registers every Tartan actor type with `registry`.
pub fn register_actors(registry: &mut Registry) {
    let config = ActorConfig {
        sleep_timeout: actor_sleep_timeout(),
        ..ActorConfig::default()
    };
    registry.register_actor_with::<Forge>(actors::FORGE, config.clone());
    registry.register_actor_with::<Identity>(actors::IDENTITY, config.clone());
    registry.register_actor_with::<Group>(actors::GROUP, config.clone());
    registry.register_actor_with::<Repo>(actors::REPO, config.clone());
    registry.register_actor_with::<Subscriber>(actors::SUBSCRIBER, config.clone());
    registry.register_actor_with::<Inbox>(actors::INBOX, config.clone());
    registry.register_actor_with::<Extension>(actors::EXTENSION, config);
}
