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
mod branch_updates;
pub mod ci;
mod clients;
mod clock;
mod deliveries;
mod envelope;
mod event_log;
mod event_pattern;
mod extensions;
#[cfg(any(test, feature = "test-utils"))]
pub mod faults;
#[cfg(not(any(test, feature = "test-utils")))]
mod faults;
mod git_objects;
pub mod inventory;
pub mod oidc_source;
mod outbox;
mod plan;
pub mod proof_cache;
pub mod provenance;
mod ref_gates;
mod remotes;
mod rollup;
mod run_gates;
mod services;
mod slug;
mod sql;
mod ui_check;
mod walgit;

pub use crate::actors::Destroy;
pub use crate::actors::ci::{
    AcquireCiSlot, CancelCiRun, CheckRegistryGrant, CiAdmissionsStatus, CiAttemptView, CiCheckView,
    CiControl, CiLeaseSlot, CiLedger, CiRunDetail, CiRunMutationReply, CiRunSummary,
    DispatchCiReply, GetCiAdmissions, GetCiRun, IdentifyAttempt, IdentifyAttemptReply,
    IngestRefUpdate, JobIdentity, ListCiChecks, ListCiRuns, ListCiSlots,
    MAX_RUNNER_EVENTS_BATCH_BYTES, ManualDispatchCi, ReconcileCi, ReconcileSummary,
    RecordRunnerEvents, RecordRunnerResult, ReleaseCiSlot, RenewCiSlot, RerunCiRun, RunOrigin,
    SetCiAdmissions, SlotAcquireResult, StartCiReply, StartCiRun, UNTRUSTED_TIER, WakeFromRepo,
};
pub use crate::actors::extension::{
    Act, Apply, Badges, CallErrorKind, CallReply, CallTool, Caller, CallerKind, Disable, Extension,
    InstallationSpec, Render, RunBranchUpdates, SignedIn, ViewContext, ViewEntity,
};
pub use crate::actors::forge::moves::{
    AddressChange, CancelMove, MovePreview, MoveQuery, MoveRefusal, MoveState, NodeMove,
    PreviewMove, StartMove,
};
pub use crate::actors::forge::{
    Forge, ListPackages, ListRecipients, ListSubscribers, Migrate, MigrationPending,
    MigrationReport, PackageInfo, PackageQuery, Placement, PublishPackage, Recipient,
    RegisterSubscriber, RootGroup, RootGroupInfo, SetPlacement, SubscriberSpec,
    valid_placement_target,
};
pub use crate::actors::group::{
    CloseGroup, CreateChild, CreateChildReply, DeleteChild, DeleteChildReply, ForgetLocation,
    GitLocation, Group, GroupStatus, GroupStatusQuery, ListChildren, NodeInfo, NodeKind,
    ResolveChild, ResolveLocation,
};
pub use crate::actors::identity::Identity;
pub use crate::actors::identity::webhooks as mcp_webhooks;
pub use crate::actors::inbox::{Inbox, ListNotifications, MarkRead, Notification, UnreadCount};
pub use crate::actors::installations::{
    InstallationInfo, InstallationQuery, ListInstallations, ProjectRef,
};
pub use crate::actors::issue_keys::IssueOwners;
#[cfg(feature = "legacy-org-seed")]
pub use crate::actors::legacy::LegacySeed;
pub use crate::actors::oci::{
    ListOciTagged, ListOciTags, MoveReleaseTag, MoveReleaseTagReply, OCI_TAGS_MAX, OciBlobQuery,
    PromoteOciImage, PromoteOciImageReply, PutOciManifest, PutOciManifestReply, RecordOciBlob,
    ResolveOciManifest,
};
pub use crate::actors::projects::{ListProjects, ProjectInfo, ProjectQuery};
pub use crate::actors::repo::{
    DeleteRepo, RecordRefEvents, RefreshMain, RefreshOutcome, Repo, RepoImage, RepoImageQuery,
    RepoStatus, RepoStatusQuery,
};
pub use crate::actors::repo_access::{
    AccessDifference, MirroredBranches, access_difference, is_mirrored,
};
pub use crate::actors::revisions::{ChangeRevisions, Revision, is_change_id};
pub use crate::actors::signing::{
    BranchSignatures, ConfigStatus, ConfigStatusQuery, ProofReferenced, RecheckOutcome,
    RecheckSignature, RefSignatures, SignatureQuery, SignatureView, Verify, VerifySchedules,
};
pub use crate::actors::subscriber::{Received, ReceivedEvent, Subscriber};
pub use crate::branch_updates::{
    BranchOutcome, BranchStrategy, BranchUpdate, BranchUpdater, CiApproval, LandingRule,
    NoBranchUpdates, PROPOSALS, RefRequest, RefusalCode, RemoteFetch, RunStartRequest, TagCreation,
    is_approved_proposal,
};
pub use crate::clients::TypedActorHandle;
pub use crate::clients::{
    ci_control_handle, ci_ledger_handle, extension_handle, forge_handle, group_handle,
    identity_handle, inbox_handle, repo_handle, subscriber_handle,
};
pub use crate::clock::{Clock, SystemClock, real_time_ms};
pub use crate::envelope::Envelope;
pub use crate::event_log::webhooks::{ReadWebhookEvents, WebhookPage};
pub use crate::event_log::{ReadEvents, ReadRecentEvents};
pub use crate::event_pattern::{EventPattern, EventPatternError};
pub use crate::extensions::{Extensions, Loaded, RegisterError, register_package};
pub use crate::git_objects::{
    ChangedPaths, CommitPage, CommitRange, ConflictPath, ConflictTerm, Conflicts,
    GIT_CACHE_MAX_BYTES, GitCache, JjCommit, ListedCommit, MemoryObjects, ObjectKind,
    ObjectNotServed, RawObject, SearchLimits, SearchMatch, SearchResult, WALK_LIMIT, Walk,
};
pub use crate::outbox::Flush;
pub use crate::plan::{
    Notify, PlanEntry, PlanQuery, PlanRef, PullEvents, Pulled, RecordedKind, Registration,
    Subscriber as EventSubscriber, WhoWants,
};
pub use crate::ref_gates::{
    GateRefs, GateReply, GatedRepo, INCOMING, RefChange, RefVia, ask_ref_gates, ref_gates,
};
pub use crate::remotes::{
    KeyOwner, NoRemotes, PushMode, PushOutcome, PushReport, RefusedRef, RemotePush, Remotes,
};
pub use crate::rollup::{PushOpenIssues, ReportOpenIssues};
pub use crate::run_gates::{
    Baseline, GateRun, GateSelect, GatedRun, Need, RunGateReply, RunNeed, RunSelect, RunStart,
    SelectAnswer, SelectableRun, Selection,
};
pub use crate::services::{
    BrowseReply, GitBrowser, GitHost, GitObjectReader, GitRepoAdmin, GitTreeReader, IdentityLimits,
    Services, git_host_browse, git_host_changed_paths, git_host_conflicts,
    git_host_forwarding_token, git_host_jj_commits, git_host_local_objects, git_host_search,
    git_host_url, install_services,
};
pub use crate::slug::{NodePath, NodePathError, PATH_MAX, Slug, SlugError};
pub use crate::ui_check::{check_action_result, check_document, check_person_nodes, safe_link};
pub use crate::walgit::{RefEvent, WalgitClient, forwarded_pusher, verify_signature};

use rivetkit::{ActorConfig, Registry};

/// The largest action call an actor accepts. Rivet's default is 64 KiB, far below its 1 MiB
/// limit on replies, and an actor-to-actor call over it fails for good: an outbox delivering one
/// large event (an import, a big config apply) would retry it forever. Reads stay well under it
/// anyway (`event_log::READ_BYTES`); this is the room for a single event that is larger.
const MAX_INCOMING_MESSAGE_BYTES: u32 = 1024 * 1024;

/// Registers every Tartan actor type with `registry`.
pub fn register_actors(registry: &mut Registry) {
    let config = || ActorConfig {
        max_incoming_message_size: MAX_INCOMING_MESSAGE_BYTES,
        ..ActorConfig::default()
    };
    registry.register_actor_with::<Forge>(actors::FORGE, config());
    registry.register_actor_with::<Identity>(actors::IDENTITY, config());
    registry.register_actor_with::<Group>(actors::GROUP, config());
    registry.register_actor_with::<Repo>(actors::REPO, config());
    registry.register_actor_with::<Subscriber>(actors::SUBSCRIBER, config());
    registry.register_actor_with::<Inbox>(actors::INBOX, config());
    registry.register_actor_with::<Extension>(actors::EXTENSION, config());
    registry.register_actor_with::<CiControl>(actors::CI_CONTROL, config());
    registry.register_actor_with::<CiLedger>(actors::CI_LEDGER, config());
}
