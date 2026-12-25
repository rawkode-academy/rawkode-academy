//! The extension actor: one per installation. Its SQLite database is the installation's own;
//! the host keeps its tables there under the `_tartan_` prefix, which the extension cannot reach.

mod attestations;
mod branch_updates;
mod builds;
mod closing;
mod failure;
mod gates;
mod inbox;
pub use failure::CallErrorKind;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::time::Duration;

use anyhow::{Result, anyhow, bail};
use async_trait::async_trait;
use rivetkit::prelude::*;
use rivetkit::{BindParam, ColumnValue, Handler, SqliteDb, SqliteTransaction, action};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tartan_extensions::contributions::{
    ContextField, RenderTarget, Slot, check_input, match_route,
};
use tartan_extensions::{
    Actor as ExtensionActor, ActorKind, CallEntry, CallEnvironment, CallLimits, CallOutcome,
    Contributes, Effect, EntityRef, ExtensionError, FALLBACK_PERMISSION, Held, InstallMode,
    Manifest, ReadContract, Right, SlotContext, SqlBackend, SqlRows, SqlValue, ToolCaller,
    apply_migrations, check_statement,
};
use tartan_telemetry::{step, wait};
use tokio::sync::{RwLock, RwLockReadGuard, RwLockWriteGuard};

use crate::Envelope;
use crate::actors::{CallerSpan, trace_actor_rpc};
use crate::actors::{Destroy, Setup, key_id, set_up};
use crate::branch_updates::RefRequest;
use crate::clients::TypedClientExt;
use crate::event_log::{EVENT_LOG_SCHEMA, ReadEvents, ReadRecentEvents, append, read, read_recent};
use crate::extensions::Loaded;
use crate::outbox::{Flush, Outbox, SubscriberSource};
use crate::plan::{PlanQuery, PlanRef};
use crate::rollup::{self, ChildCount, PushOpenIssues, ROLLUP_SCHEMA};
use crate::services::services;
use crate::sql::{param_integer, param_text, text};
use crate::{PullEvents, Pulled};

pub use branch_updates::RunBranchUpdates;
use branch_updates::{BRANCH_UPDATES_SCHEMA, CalledBy, GitGrant};
use builds::Starter;

/// The operation of installing a version of the extension or giving it a new configuration.
const INIT: &str = "extension.init";

/// Maximum nested extension-to-extension tool call depth.
const MAX_CALL_DEPTH: usize = 8;

/// Maximum time a nested extension-to-extension call waits for the target installation's lock
/// before returning `unavailable` (prevents AB-BA cross-call deadlocks).
const NESTED_LOCK_TIMEOUT: Duration = Duration::from_secs(5);

/// Maximum active scheduled timers per installation.
const MAX_ACTIVE_TIMERS: usize = 256;

/// Maximum timer key length in bytes.
const MAX_TIMER_KEY_BYTES: usize = 256;

/// Maximum future horizon for `Effect::SetTimer` (365 days in milliseconds).
const MAX_TIMER_HORIZON_MS: i64 = 365 * 24 * 60 * 60 * 1000;

/// How long a timer waits when the repository could not be asked for the plan.
const TIMER_RETRY_MS: i64 = 30_000;

/// Transaction timeout for a single read-only SQL statement.
const READ_ONLY_TX_TIMEOUT: Duration = Duration::from_secs(10);

/// Times a wait for an installation's lock, whether it is got or given up on.
struct LockWait {
    call: &'static str,
    started: std::time::Instant,
}

impl LockWait {
    fn start(call: &'static str) -> Self {
        Self {
            call,
            started: std::time::Instant::now(),
        }
    }
}

impl Drop for LockWait {
    fn drop(&mut self) {
        tartan_telemetry::metrics().record_extension_lock_wait(self.call, self.started.elapsed());
    }
}

/// The [`Extension::seen`] of an installation that must ask for its entry in the plan first.
const NEVER: i64 = -1;

/// The extension actor.
pub struct Extension {
    git_bindings: branch_updates::GitBindings,
    id: String,
    outbox: Arc<Outbox>,
    // The revision of the repository's plan the installation runs with, [`NEVER`] while it has
    // none or is disabled. A call made with a newer one waits until it is applied.
    seen: AtomicI64,
    // Read lock for read-only calls (`Render`, `Badges`, read-only `CallTool`); write lock for
    // mutating calls, migrations, upgrades, disable and destroy.
    calls: RwLock<()>,
    // Tracks whether a read-only statement ever failed to reset connection-scoped
    // `PRAGMA query_only = OFF`, so the next DB operation clears it before proceeding.
    query_only_dirty: Arc<AtomicBool>,
    // Held while the branch update queue runs, so each update runs once at a time.
    updating: tokio::sync::Mutex<()>,
    // The same for fetches from other repositories.
    fetching: tokio::sync::Mutex<()>,
    // The events it was told of, being fetched and handled.
    inbox: inbox::InboxState,
    timers: Arc<timers::Recovery>,
}

// `org_id` holds the parent group's id: a migrated org's id is its group's, so the column keeps
// its name.
const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS _tartan_installation (
        id TEXT PRIMARY KEY,
        extension_id TEXT NOT NULL,
        version TEXT NOT NULL,
        digest TEXT NOT NULL,
        config TEXT NOT NULL,
        org_id TEXT NOT NULL,
        repo_id TEXT NOT NULL,
        path TEXT NOT NULL,
        disabled INTEGER NOT NULL DEFAULT 0,
        project TEXT,
        revision INTEGER NOT NULL DEFAULT 0,
        registrations TEXT
    );
    CREATE TABLE IF NOT EXISTS _tartan_cursors (
        source TEXT PRIMARY KEY,
        seq INTEGER NOT NULL,
        through INTEGER DEFAULT 0,
        repo_id TEXT,
        attempts INTEGER NOT NULL DEFAULT 0,
        next_at INTEGER NOT NULL DEFAULT 0
    );
    CREATE TABLE IF NOT EXISTS _tartan_dead_letters (
        source TEXT NOT NULL,
        seq INTEGER NOT NULL,
        type TEXT NOT NULL,
        reason TEXT NOT NULL,
        at_ms INTEGER NOT NULL,
        body TEXT,
        PRIMARY KEY (source, seq)
    );
    CREATE TABLE IF NOT EXISTS _tartan_kv (
        key TEXT PRIMARY KEY,
        value BLOB NOT NULL
    );
    CREATE TABLE IF NOT EXISTS _tartan_timers (
        key TEXT PRIMARY KEY,
        event_id TEXT NOT NULL,
        at_ms INTEGER NOT NULL,
        generation TEXT NOT NULL DEFAULT '',
        pending INTEGER NOT NULL DEFAULT 0,
        opening TEXT
    );
";

/// What an installation runs and where.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstallationSpec {
    /// The installation's id, which is also the actor's key.
    pub installation_id: String,
    /// The extension's id, such as `issues.tartan.rawkode.academy`.
    pub extension_id: String,
    /// The package version.
    pub version: String,
    /// The package digest.
    pub digest: String,
    /// The installation's configuration, as JSON.
    pub config: String,
    /// The group the repository belongs to.
    pub parent_id: String,
    /// The repository the installation is on.
    pub repo_id: String,
    /// The repository's path.
    pub path: String,
    /// The project of the repository the installation is on, or `None` for the repository's
    /// own installations.
    #[serde(default)]
    pub project: Option<crate::actors::installations::ProjectRef>,
}

/// The reply of an extension call: its JSON result, or the error it returned.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CallReply {
    /// The call's JSON result.
    Ok(Value),
    /// The extension refused or failed the call.
    Failed {
        /// `denied`, `not_found`, `invalid`, `conflict`, `unavailable` or `internal`.
        kind: CallErrorKind,
        /// The installation changed between discovery and invocation. Only
        /// the host can set this hint. Older senders omit it.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        stale_pin: bool,
        /// The extension's message.
        message: String,
    },
}

/// Makes the installation what the repository's plan says at `plan`, if it is behind, as any call
/// made with that plan would: a new package runs its migrations and `init`, new settings are
/// stored, and a disabled installation is enabled. Repeating it changes nothing.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Apply {
    /// The plan.
    pub plan: PlanRef,
}

impl Action for Apply {
    type Output = ();

    const NAME: &'static str = "apply";
}

/// Disables the installation: its configuration removed it. Its data is kept, so configuring it
/// again restores it; until then every call is refused.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Disable {
    /// The plan that removed it. An installation that has seen a newer one is back already.
    #[serde(default)]
    pub plan: Option<PlanRef>,
}

impl Action for Disable {
    type Output = ();

    const NAME: &'static str = "disable";
}

/// Who a call acts for (spec: extension-runtime): a person, or an agent acting on behalf of
/// one. The gateway builds it from the request's principal; the extension sees it as the slot
/// context's `viewer`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Caller {
    /// A person, or an agent acting for one.
    pub kind: CallerKind,
    /// The person's DID, or `token:<id>` for an access token.
    pub id: String,
    /// The DID an agent acts for.
    pub on_behalf_of: Option<String>,
    /// How the person signed in. None for guests, jobs and the forge itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signed_in: Option<SignedIn>,
}

/// How the person behind a [`Caller`] signed in. Extensions read it as `extra.signedIn`, so that
/// one can ask for a person at a browser, which a program with their `tt` sign-in isn't.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignedIn {
    /// The web's cookie.
    Browser,
    /// The sign-in that `tt` holds.
    Cli,
    /// An access token.
    Token,
}

/// The kinds of [`Caller`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CallerKind {
    /// A signed-in person.
    User,
    /// An access token acting for a person.
    Agent,
    /// The installation itself, for events and timers.
    Ext,
}

impl Caller {
    /// A signed-in person.
    pub fn user(did: impl Into<String>) -> Self {
        Self {
            kind: CallerKind::User,
            id: did.into(),
            on_behalf_of: None,
            signed_in: None,
        }
    }

    /// The same caller, signed in as `signed_in`.
    #[must_use]
    pub fn signed_in(self, signed_in: SignedIn) -> Self {
        Self {
            signed_in: Some(signed_in),
            ..self
        }
    }

    /// An access token acting for `did`.
    pub fn agent(token_id: &str, did: impl Into<String>) -> Self {
        Self {
            kind: CallerKind::Agent,
            id: format!("token:{token_id}"),
            on_behalf_of: Some(did.into()),
            signed_in: Some(SignedIn::Token),
        }
    }

    /// The caller as the extension world describes it.
    fn to_extension(&self) -> ExtensionActor {
        ExtensionActor {
            kind: match self.kind {
                CallerKind::User => ActorKind::User,
                CallerKind::Agent => ActorKind::Agent,
                CallerKind::Ext => ActorKind::Ext,
            },
            id: self.id.clone(),
            on_behalf_of: self.on_behalf_of.clone(),
        }
    }
}

/// Calls one of the extension's tools.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CallTool {
    /// Authenticated MCP opening metadata. Never inherited by nested calls
    /// or placed in the guest's arguments, viewer, or event stream.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opening: Option<crate::provenance::McpOpening>,
    /// The plan the caller found the installation in.
    #[serde(default)]
    pub plan: Option<PlanRef>,
    /// Optional `<installation_id>.<digest>` from discovery. Checked while holding the call
    /// lock so an upgrade or replacement cannot silently change a tool's contract.
    #[serde(default)]
    pub pin: Option<String>,
    /// One additional operation approved by the gateway for a read token.
    /// Never pass that extra right on to another installation.
    #[serde(default)]
    pub granted: bool,
    /// The tool.
    pub tool: String,
    /// Its JSON arguments.
    pub args: Value,
    /// The principal calling it.
    pub viewer: Caller,
    /// The principal's rights (`read`, `participate`, `write`, `admin`) and permissions in the
    /// repository (`pulls.land`; see [`tartan_config::access`]). The call is refused
    /// unless the tool's declared `access` (`read`, `participate` or `write`; missing or unknown
    /// is `write`) is within them. Someone who may only read runs a `read` tool read-only (no
    /// writes or effects; calls to other installations are read-only too); every nested call
    /// is checked against the same rights. The extension sees them in `slot-context.rights`.
    #[serde(default)]
    pub rights: Vec<String>,
}

impl Action for CallTool {
    type Output = CallReply;

    const NAME: &'static str = "callTool";
}

/// Extension-to-extension tool call carrying the active installation call chain for
/// cycle and depth detection.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CallToolNested {
    /// The underlying tool call.
    pub call: CallTool,
    /// Installation IDs already active on this call chain.
    pub call_stack: Vec<String>,
    /// Only a declared `read` may answer a project fallback or a consumer read contract.
    #[serde(default)]
    pub read_only: bool,
}

/// Where a tool call comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Nesting {
    /// The forge itself.
    Outer,
    /// Another installation of the same place.
    Nested,
    /// A project fallback or a consumer read contract.
    ReadOnly,
}

impl Action for CallToolNested {
    type Output = CallReply;

    const NAME: &'static str = "callToolNested";
}

/// Where a view is shown, as the web gives it: the context a contribution's slot may provide
/// to `render` and `on-action`. The host keeps only what the slot's catalogue entry provides.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ViewContext {
    /// The path below the extension's base page, matched against the page's route.
    #[serde(default)]
    pub route: Option<String>,
    /// The Git ref or JJ change shown.
    #[serde(default, rename = "ref")]
    pub git_ref: Option<String>,
    /// The file shown.
    #[serde(default)]
    pub path: Option<String>,
    /// The entity shown.
    #[serde(default)]
    pub entity: Option<ViewEntity>,
}

/// An entity a view is about: `{kind: issue, id: "12"}`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ViewEntity {
    /// Its kind.
    pub kind: String,
    /// Its id.
    pub id: String,
}

/// Renders one of the extension's contributions (a page, or a slot contribution that renders
/// in place); the extension may only read.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Render {
    /// The plan the caller found the installation in.
    #[serde(default)]
    pub plan: Option<PlanRef>,
    /// The contribution's id: a page's, or a slot contribution's.
    pub contribution: String,
    /// Properties for the render.
    pub props: Value,
    /// Where it is shown.
    #[serde(default)]
    pub context: ViewContext,
    /// The principal viewing it.
    pub viewer: Caller,
    /// The principal's rights (`read`, `participate`, `write`, `admin`); the contribution's right must be
    /// among them.
    #[serde(default)]
    pub rights: Vec<String>,
}

impl Action for Render {
    type Output = CallReply;

    const NAME: &'static str = "render";
}

/// Runs one of the extension's declared actions.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Act {
    /// The plan the caller found the installation in.
    #[serde(default)]
    pub plan: Option<PlanRef>,
    /// The action.
    pub action: String,
    /// Its JSON payload, checked against the action's declared input.
    pub payload: Value,
    /// The contribution whose view it came from, if any.
    #[serde(default)]
    pub contribution: Option<String>,
    /// Where that view is shown.
    #[serde(default)]
    pub context: ViewContext,
    /// The principal acting.
    pub viewer: Caller,
    /// The principal's rights; the action's right must be among them.
    #[serde(default)]
    pub rights: Vec<String>,
}

impl Action for Act {
    type Output = CallReply;

    const NAME: &'static str = "act";
}

/// The installation's badge values: `badges`, filtered to the keys its slot contributions
/// declare. `{}` when it declares none, without calling the extension.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Badges {
    /// The plan the caller found the installation in.
    #[serde(default)]
    pub plan: Option<PlanRef>,
    /// The principal viewing them.
    pub viewer: Caller,
    /// The principal's rights.
    #[serde(default)]
    pub rights: Vec<String>,
}

impl Action for Badges {
    type Output = CallReply;

    const NAME: &'static str = "badges";
}

mod timers;

/// Legacy key-only schedule retained while old events drain.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Timer {
    /// The timer's key.
    pub key: String,
}

impl Action for Timer {
    type Output = ();

    const NAME: &'static str = "timer";
}

/// The installation's own tables, beside the extension's. The columns are those that tables made by
/// earlier versions lack.
const SETUP: &[Setup] = &[
    Setup::Schema(EVENT_LOG_SCHEMA),
    column("_tartan_events", "traceparent", "TEXT"),
    column("_tartan_events", "tracestate", "TEXT"),
    column("_tartan_installation", "project", "TEXT"),
    column(
        "_tartan_installation",
        "revision",
        "INTEGER NOT NULL DEFAULT 0",
    ),
    column("_tartan_installation", "registrations", "TEXT"),
    Setup::Schema(SCHEMA),
    column("_tartan_timers", "generation", "TEXT NOT NULL DEFAULT ''"),
    column("_tartan_timers", "pending", "INTEGER NOT NULL DEFAULT 0"),
    column("_tartan_timers", "opening", "TEXT"),
    column("_tartan_cursors", "through", "INTEGER DEFAULT 0"),
    column("_tartan_cursors", "repo_id", "TEXT"),
    column("_tartan_cursors", "attempts", "INTEGER NOT NULL DEFAULT 0"),
    column("_tartan_cursors", "next_at", "INTEGER NOT NULL DEFAULT 0"),
    column("_tartan_dead_letters", "body", "TEXT"),
    Setup::Schema(inbox::INBOX_SCHEMA),
    Setup::Schema(BRANCH_UPDATES_SCHEMA),
    Setup::Schema(ROLLUP_SCHEMA),
];

const fn column(table: &'static str, column: &'static str, declaration: &'static str) -> Setup {
    Setup::Column {
        table,
        column,
        declaration,
    }
}

#[async_trait]
impl Actor for Extension {
    type Input = ();
    type Actions = (
        Apply,
        Disable,
        CallTool,
        CallToolNested,
        Render,
        Act,
        Badges,
        crate::plan::Notify,
        inbox::RunInbox,
        closing::CloseIssues,
        Timer,
        timers::TimerDue,
        RunBranchUpdates,
        crate::ref_gates::GateRefs,
        crate::run_gates::GateRun,
        crate::run_gates::GateSelect,
        ReadEvents,
        ReadRecentEvents,
        crate::ReadWebhookEvents,
        Flush,
        PullEvents,
        PushOpenIssues,
        Destroy,
    );
    type Events = ();
    type ConnParams = ();
    type Action = action::Raw;

    crate::actors::note_callers!();

    async fn create(ctx: &Ctx<Self>) -> Result<Self> {
        set_up(ctx.sql(), SETUP).await?;
        let id = key_id(ctx.key())?;
        let outbox = Outbox::new(format!("extension:{id}"));
        let repo = ctx
            .sql()
            .query(
                // One from before the plan asks for what it registered for.
                "SELECT repo_id, project, revision, disabled OR registrations IS NULL
                 FROM _tartan_installation",
                None,
            )
            .await?;
        let mut seen = NEVER;
        if let Some(row) = repo.rows.first() {
            if crate::sql::integer(row, 3)? == 0 {
                seen = crate::sql::integer(row, 2)?;
            }
            outbox.set_repo(text(row, 0)?);
            outbox.set_project(
                project_of(crate::sql::optional_text(row, 1)?)?
                    .map_or_else(String::new, |project| project.name),
            );
        }
        let svc = services()?;
        Ok(Self {
            git_bindings: branch_updates::GitBindings {
                browser: svc.git_host.clone(),
                objects: svc.git_host.clone(),
                remotes: svc.remotes.clone(),
            },
            outbox,
            id,
            seen: AtomicI64::new(seen),
            calls: RwLock::new(()),
            query_only_dirty: Arc::new(AtomicBool::new(false)),
            updating: tokio::sync::Mutex::new(()),
            fetching: tokio::sync::Mutex::new(()),
            inbox: inbox::InboxState::default(),
            timers: Arc::default(),
        })
    }

    async fn on_start(self: Arc<Self>, ctx: Ctx<Self>) -> Result<()> {
        self.timers.wake(&ctx, &self.id, true);
        self.outbox.flush_later(&ctx, SubscriberSource::Forge);
        push_open_issues_later(&ctx, &self.id);
        if branch_updates::waiting(&ctx).await? {
            self.run_branch_updates_later(&ctx);
        }
        if inbox::undone(&ctx).await? {
            self.run_inbox_later(&ctx);
        }
        Ok(())
    }
}

/// Validated effects to store alongside the guest mutation.
struct PreparedEffects {
    emitted: Vec<(String, Value)>,
    timers: BTreeMap<String, i64>,
    branch_updates: Vec<RefRequest>,
}

/// Only explicit policy refusals are attributable to the submitted effects.
/// A host error leaves the event in the inbox for recovery.
#[derive(Debug, thiserror::Error)]
enum StageError {
    #[error(transparent)]
    Rejected(anyhow::Error),
    #[error(transparent)]
    Host(#[from] anyhow::Error),
}

/// Post-commit follow-up flags computed while appending events inside the call transaction.
struct CommitEffectsOutcome {
    has_emitted: bool,
    push_open_issues: bool,
    has_timers: bool,
    has_branch_updates: bool,
}

impl Extension {
    async fn ensure_query_only_clean(&self, ctx: &Ctx<Self>) -> Result<()> {
        ensure_query_only_clean_db(ctx.sql(), &self.query_only_dirty).await
    }

    /// Waits for calls that change the installation to end.
    async fn read_calls(&self, call: &'static str) -> RwLockReadGuard<'_, ()> {
        let waiting = LockWait::start(call);
        let guard = self.calls.read().await;
        drop(waiting);
        guard
    }

    /// Waits for every other call to end.
    async fn write_calls(&self, call: &'static str) -> RwLockWriteGuard<'_, ()> {
        let waiting = LockWait::start(call);
        let guard = self.calls.write().await;
        drop(waiting);
        guard
    }

    async fn begin_call_tx(
        &self,
        ctx: &Ctx<Self>,
        name: &str,
        limits: CallLimits,
    ) -> Result<SqliteTransaction> {
        self.ensure_query_only_clean(ctx).await?;
        let tx_timeout = limits.timeout.saturating_add(Duration::from_secs(5));
        ctx.sql()
            .begin_named_transaction(Some(name), Some(tx_timeout))
            .await
    }

    async fn spec(&self, ctx: &Ctx<Self>) -> Result<Option<InstallationSpec>> {
        let result = ctx
            .sql()
            .query(
                "SELECT extension_id, version, digest, config, org_id, repo_id, path, project
                 FROM _tartan_installation",
                None,
            )
            .await?;
        let Some(row) = result.rows.first() else {
            return Ok(None);
        };
        Ok(Some(InstallationSpec {
            installation_id: self.id.clone(),
            extension_id: text(row, 0)?,
            version: text(row, 1)?,
            digest: text(row, 2)?,
            config: text(row, 3)?,
            parent_id: text(row, 4)?,
            repo_id: text(row, 5)?,
            path: text(row, 6)?,
            project: project_of(crate::sql::optional_text(row, 7)?)?,
        }))
    }

    async fn disabled(&self, ctx: &Ctx<Self>) -> Result<bool> {
        let result = ctx
            .sql()
            .query("SELECT disabled FROM _tartan_installation", None)
            .await?;
        match result.rows.first() {
            Some(row) => Ok(crate::sql::integer(row, 0)? != 0),
            None => Ok(false),
        }
    }

    async fn installed(&self, ctx: &Ctx<Self>) -> Result<(InstallationSpec, Loaded)> {
        let Some(spec) = self.spec(ctx).await? else {
            bail!("installation {} has not been initialized", self.id);
        };
        if self.disabled(ctx).await? {
            bail!(
                "{} is not installed: its configuration removed it",
                spec.extension_id
            );
        }
        let loaded = services()?
            .extensions
            .load(&spec.extension_id, &spec.version, &spec.digest)
            .await?;
        Ok((spec, loaded))
    }

    /// The environment of a call: defaults `caller` to `None` (fail closed) and selects limits
    /// from the manifest clamped to host maxima. Handlers that allow outbound extension calls
    /// must set `env.caller` explicitly with the appropriate rights and call stack.
    fn environment(
        &self,
        spec: &InstallationSpec,
        loaded: &Loaded,
        entry: CallEntry,
        sql: Arc<dyn SqlBackend>,
    ) -> CallEnvironment {
        CallEnvironment {
            sql,
            config: spec.config.clone(),
            installation: installed_at(spec),
            limits: loaded.package.manifest.limits_for(entry),
            label: format!("{}@{}", spec.extension_id, self.id),
            caller: None,
            git: None,
            builds: None,
            statements: None,
        }
    }

    fn read_only_sql(&self, ctx: &Ctx<Self>) -> Arc<dyn SqlBackend> {
        Arc::new(ActorSql::ReadOnly {
            db: ctx.sql().clone(),
            query_only_dirty: Arc::clone(&self.query_only_dirty),
        })
    }

    fn tx_sql(&self, ctx: &Ctx<Self>, tx: SqliteTransaction) -> Arc<dyn SqlBackend> {
        Arc::new(ActorSql::Tx {
            db: ctx.sql().clone(),
            tx: Box::new(tx),
            query_only_dirty: Arc::clone(&self.query_only_dirty),
        })
    }

    /// The installation's `calls` import acting for `viewer` with `rights` and active
    /// `call_stack`: every tool it calls must declare access within `rights`, empty rights fail
    /// closed, and self-calls or cycles in `call_stack` are refused.
    fn caller(
        &self,
        ctx: &Ctx<Self>,
        spec: &InstallationSpec,
        loaded: &Loaded,
        viewer: &Caller,
        rights: Vec<String>,
        mut call_stack: Vec<String>,
    ) -> Option<Arc<dyn ToolCaller>> {
        if !call_stack.contains(&self.id) {
            call_stack.push(self.id.clone());
        }
        ctx.client().ok().map(|client| {
            Arc::new(InstallationCaller {
                client,
                pool: ctx.inner().client_pool_name().map(str::to_owned),
                caller_installation_id: self.id.clone(),
                caller_extension_id: spec.extension_id.clone(),
                repo_id: spec.repo_id.clone(),
                project: spec
                    .project
                    .as_ref()
                    .map_or_else(String::new, |p| p.name.clone()),
                allowed: loaded.package.manifest.raw["permissions"]["calls"].clone(),
                reads: loaded.package.manifest.read_contracts.clone(),
                viewer: viewer.clone(),
                rights,
                call_stack,
            }) as Arc<dyn ToolCaller>
        })
    }

    /// Validates and prepares buffered effects before committing the transaction.
    fn prepare_effects(
        &self,
        spec: &InstallationSpec,
        manifest: &Manifest,
        by: Option<CalledBy<'_>>,
        effects: Vec<Effect>,
    ) -> Result<PreparedEffects> {
        let viewer = by.map(|by| by.viewer);
        let now_ms = crate::sql::now_ms();
        let mut emitted = Vec::new();
        let mut timers = BTreeMap::new();
        let mut updates = Vec::new();
        for effect in effects {
            match effect {
                Effect::Emit {
                    kind,
                    subject,
                    data,
                } => {
                    if !valid_event_kind(&kind) {
                        tracing::warn!(installation = %self.id, %kind,
                            "dropped an emitted event with an invalid type");
                        continue;
                    }
                    let subject = subject.map(|s| json!({ "kind": s.kind, "id": s.id }));
                    let mut envelope = json!({
                        "installation_id": self.id,
                        "parent_id": spec.parent_id,
                        "repo_id": spec.repo_id,
                        "path": spec.path,
                        "subject": subject,
                        "data": serde_json::from_str::<Value>(&data)?,
                    });
                    // Inbox metadata is derived from the host's authenticated caller
                    // and installed scope, never an extension-supplied actor or URL.
                    if let Some(notice) = viewer
                        .and_then(|viewer| inbox_notice(&envelope, viewer, spec))
                        .or_else(|| holders_notice(&envelope, spec, manifest))
                    {
                        envelope["notice"] = notice;
                    }
                    emitted.push((format!("x.{}.{kind}", spec.extension_id), envelope));
                }
                Effect::SetTimer { key, at_ms } => {
                    let at_ms = validate_timer(&key, at_ms, now_ms)?;
                    // Last write for the same key wins within one call.
                    timers.insert(key, at_ms);
                }
                Effect::GitUpdate(update) => {
                    updates.push(RefRequest::Update(branch_updates::requested(update, by)?));
                }
                Effect::GitTag(tag) => {
                    updates.push(RefRequest::Tag(branch_updates::requested_tag(tag, by)?));
                }
                Effect::GitPush(push) => {
                    updates.push(RefRequest::Push(branch_updates::requested_push(push)));
                }
                Effect::GitFetch(fetch) => {
                    updates.push(RefRequest::Fetch(branch_updates::requested_fetch(
                        fetch, viewer,
                    )?));
                }
                Effect::GitApprove(approval) => {
                    updates.push(RefRequest::Approve(branch_updates::requested_approval(
                        approval, viewer,
                    )?));
                }
                Effect::BuildStart(start) => {
                    updates.push(RefRequest::Start(builds::requested_start(start, viewer)));
                }
            }
        }
        Ok(PreparedEffects {
            emitted,
            timers,
            branch_updates: updates,
        })
    }

    /// Commit timer intents, branch updates and emitted events with the guest writes.
    async fn stage_effects_in_tx(
        &self,
        tx: &SqliteTransaction,
        spec: &InstallationSpec,
        prepared: PreparedEffects,
    ) -> Result<CommitEffectsOutcome, StageError> {
        if !prepared.timers.is_empty() {
            let existing = tx
                .execute("SELECT key FROM _tartan_timers WHERE opening IS NULL", None)
                .await?;
            let existing_keys: BTreeSet<String> = existing
                .rows
                .iter()
                .map(|row| text(row, 0))
                .collect::<Result<_>>()?;
            let new_keys = prepared
                .timers
                .keys()
                .filter(|k| !existing_keys.contains(*k))
                .count();
            if existing_keys.len().saturating_add(new_keys) > MAX_ACTIVE_TIMERS {
                return Err(StageError::Rejected(anyhow!(
                    "installation exceeded maximum of {MAX_ACTIVE_TIMERS} active timers"
                )));
            }
            timers::store(tx, &prepared.timers).await?;
        }

        if !prepared.emitted.is_empty() {
            crate::faults::fail(&self.id, "stage_branch_updates")?;
        }
        branch_updates::store(tx, &prepared.branch_updates).await?;
        let has_emitted = !prepared.emitted.is_empty();
        let mut push_open_issues = false;
        if has_emitted {
            let source = self.outbox_source();
            let counted = !tx
                .execute("SELECT 1 FROM _tartan_open_total", None)
                .await?
                .rows
                .is_empty();
            let snapshots: Vec<ChildCount> = prepared
                .emitted
                .iter()
                .filter_map(|(kind, data)| issue_count(&spec.extension_id, kind, &data["data"]))
                .collect();
            let count_now = !counted || !snapshots.is_empty();
            for (kind, data) in prepared.emitted {
                append(tx, &source, &kind, data).await?;
                crate::faults::fail(&self.id, "staged_event")?;
            }
            let changed = if snapshots.is_empty() {
                false
            } else if counted {
                rollup::record_in(tx, &snapshots).await?
            } else {
                rollup::store_in(tx, &snapshots).await?;
                false
            };
            push_open_issues = changed || (count_now && !counted);
        }

        Ok(CommitEffectsOutcome {
            has_emitted,
            push_open_issues,
            has_timers: !prepared.timers.is_empty(),
            has_branch_updates: !prepared.branch_updates.is_empty(),
        })
    }

    /// Wake independent workers after commit. A scheduler outage must not
    /// turn an accepted guest write into a rejected call.
    async fn finish_committed_effects(
        &self,
        ctx: &Ctx<Self>,
        outcome: CommitEffectsOutcome,
    ) -> Result<()> {
        if outcome.has_timers {
            self.timers.wake(ctx, &self.id, false);
        }
        if outcome.has_emitted {
            self.outbox.flush_later(ctx, SubscriberSource::Forge);
        }
        if outcome.has_branch_updates {
            branch_updates::schedule(ctx, 0).await;
        }
        if outcome.push_open_issues {
            push_open_issues_later(ctx, &self.id);
        }
        Ok(())
    }

    pub(crate) fn outbox_source(&self) -> String {
        format!("extension:{}", self.id)
    }

    async fn handle_call_tool(
        &self,
        ctx: Ctx<Self>,
        action: CallTool,
        call_stack: Vec<String>,
        nesting: Nesting,
    ) -> Result<CallReply> {
        let nested = nesting != Nesting::Outer;
        let read_only = nesting == Nesting::ReadOnly;
        if nested {
            if call_stack.len() >= MAX_CALL_DEPTH {
                return Ok(refusal(
                    CallErrorKind::Denied,
                    format!("maximum extension call depth ({MAX_CALL_DEPTH}) exceeded"),
                ));
            }
            if call_stack.contains(&self.id) {
                return Ok(refusal(
                    CallErrorKind::Denied,
                    format!("cyclic extension call to installation {}", self.id),
                ));
            }
        }

        if nested {
            let current = self.keep_up(&ctx, action.plan.as_ref());
            match tokio::time::timeout(NESTED_LOCK_TIMEOUT, current).await {
                Ok(current) => current?,
                Err(_) => {
                    return Ok(refusal(
                        CallErrorKind::Unavailable,
                        "target extension is busy".to_owned(),
                    ));
                }
            }
        } else {
            self.keep_up(&ctx, action.plan.as_ref()).await?;
        }

        // First determine whether this tool runs read-only or read-write. Acquire the lock
        // before reading spec/manifest so `pin` checks cannot race with upgrades.
        let _write_guard;
        let _read_guard;
        if nested {
            // Bound nested waits to avoid a cross-installation deadlock. Only callers
            // constrained to reads can share a lock before we know the target manifest.
            let definitely_read_only = read_only || (!action.granted && reads_only(&action.rights));
            if definitely_read_only {
                let Ok(guard) =
                    tokio::time::timeout(NESTED_LOCK_TIMEOUT, self.read_calls("call-tool")).await
                else {
                    return Ok(refusal(
                        CallErrorKind::Unavailable,
                        "target extension is busy".to_owned(),
                    ));
                };
                _read_guard = Some(guard);
                _write_guard = None;
            } else {
                let Ok(guard) =
                    tokio::time::timeout(NESTED_LOCK_TIMEOUT, self.write_calls("call-tool")).await
                else {
                    return Ok(refusal(
                        CallErrorKind::Unavailable,
                        "target extension is busy".to_owned(),
                    ));
                };
                _write_guard = Some(guard);
                _read_guard = None;
            }
        } else {
            let definitely_read_only = !action.granted && reads_only(&action.rights);
            if definitely_read_only {
                _read_guard = Some(self.read_calls("call-tool").await);
                _write_guard = None;
            } else {
                _write_guard = Some(self.write_calls("call-tool").await);
                _read_guard = None;
            }
        }

        let (spec, loaded) = self.installed(&ctx).await?;
        if let Some(pin) = &action.pin
            && *pin != format!("{}.{}", spec.installation_id, spec.digest)
        {
            return Ok(CallReply::Failed {
                kind: CallErrorKind::Conflict,
                stale_pin: true,
                message: "installation changed; list tools again".to_owned(),
            });
        }
        let mut context = slot_context(&spec, &action.viewer);
        let manifest = &loaded.package.manifest;
        let contract = ToolContract::resolve(manifest.contributes.tool(&action.tool));
        let declared = contract.right;
        let allow = &contract.allow;
        if read_only && declared != Right::Read {
            return Ok(refusal(
                CallErrorKind::Denied,
                format!(
                    "the calling extension may only read: {} {} is declared access {}",
                    spec.extension_id,
                    action.tool,
                    declared.as_str()
                ),
            ));
        }
        // Keep the token's actual rights intact for nested calls. Augment only the
        // pinned outer tool after checking the immutable manifest under this lock.
        let mut local = action.rights.clone();
        if action.granted {
            if action.pin.is_none()
                || action.viewer.kind != CallerKind::Agent
                || action.rights != ["read"]
                || declared == Right::Read
            {
                return Ok(refusal(CallErrorKind::Denied, "invalid tool grant".into()));
            }
            local.push(declared.as_str().into());
        }
        if Right::set(&local).is_empty() {
            return Ok(refusal(CallErrorKind::Denied, "read right required".into()));
        }
        let held = Held::new(&local, manifest);
        grant(&mut context, &held);
        if !held.allows(declared, allow) {
            let takes = takes(manifest, allow);
            let message = if reads_only(&local) {
                format!(
                    "read-only: {} {} changes data; it takes {takes}",
                    spec.extension_id, action.tool
                )
            } else {
                format!(
                    "{} {} is declared access {}: participants may call only participate \
                     tools; it takes {takes}",
                    spec.extension_id,
                    action.tool,
                    declared.as_str()
                )
            };
            return Ok(CallReply::Failed {
                kind: CallErrorKind::Denied,
                stale_pin: false,
                message,
            });
        }

        // Both outer and nested calls pass through this point, under the same
        // installation lock as the pin and access checks. Do not start a guest
        // or open its write transaction until its arguments have been checked.
        if let Err(problem) = contract.validate(&action.args) {
            return Ok(failed(ExtensionError::Invalid(problem)));
        }
        if contract.read_only || reads_only(&local) {
            let mut env =
                self.environment(&spec, &loaded, CallEntry::Tool, self.read_only_sql(&ctx));
            env.caller = self.caller(
                &ctx,
                &spec,
                &loaded,
                &action.viewer,
                read_rights(),
                call_stack,
            );
            env.git = self.git(&ctx, &spec, &loaded, None);
            env.builds = self.builds(&ctx, &spec, &loaded, Starter::Nobody);
            let outcome = loaded
                .component
                .call_read_tool(env, &action.tool, &action.args.to_string(), &context)
                .await?;
            return Ok(parse_json_reply(outcome.result));
        }

        let limits = loaded.package.manifest.limits_for(CallEntry::Tool);
        let tx = self.begin_call_tx(&ctx, "ext_call_tool", limits).await?;
        let mut env = self.environment(
            &spec,
            &loaded,
            CallEntry::Tool,
            self.tx_sql(&ctx, tx.clone()),
        );
        env.caller = self.caller(
            &ctx,
            &spec,
            &loaded,
            &action.viewer,
            action.rights.clone(),
            call_stack,
        );
        let git_grant = GitGrant {
            viewer: &action.viewer,
            held: &Held::new(&action.rights, manifest),
        };
        env.git = self.git(&ctx, &spec, &loaded, Some(&git_grant));
        env.statements = attestations::allowed(&loaded.package.manifest.permissions);
        env.builds = self.builds(&ctx, &spec, &loaded, Starter::Person(&git_grant));
        let by = CalledBy {
            viewer: &action.viewer,
            rights: &action.rights,
        };
        let outcome = match loaded
            .component
            .call_tool(env, &action.tool, &action.args.to_string(), &context)
            .await
        {
            Ok(outcome) => outcome,
            Err(error) => {
                let _ = tx.rollback().await;
                return Err(error);
            }
        };
        let reply = parse_json_reply(outcome.result);
        if !matches!(reply, CallReply::Ok(_)) {
            let _ = tx.rollback().await;
            return Ok(reply);
        }
        let prepared = match self.prepare_effects(
            &spec,
            &loaded.package.manifest,
            Some(by),
            outcome.effects,
        ) {
            Ok(prepared) => prepared,
            Err(error) => {
                let _ = tx.rollback().await;
                return Err(error);
            }
        };
        let mut staged = match self.stage_effects_in_tx(&tx, &spec, prepared).await {
            Ok(staged) => staged,
            Err(error) => {
                let _ = tx.rollback().await;
                return Err(error.into());
            }
        };
        if !nested
            && crate::provenance::enabled()
            && spec.project.is_none()
            && spec.extension_id == "pulls.tartan.rawkode.academy"
            && action.tool == "open"
            && let (Some(opening), CallReply::Ok(value)) = (&action.opening, &reply)
        {
            match timers::stage_opening(&tx, &spec.repo_id, opening, value).await {
                Ok(queued) => staged.has_timers |= queued,
                Err(error) => {
                    let _ = tx.rollback().await;
                    return Err(error);
                }
            }
        }
        if let Err(error) = tx.commit().await {
            let _ = tx.rollback().await;
            return Err(error);
        }
        self.finish_committed_effects(&ctx, staged).await?;
        Ok(reply)
    }
}

impl Extension {
    /// Applies the repository's plan first when a call was made with a newer one than the
    /// installation has seen.
    async fn keep_up(&self, ctx: &Ctx<Self>, plan: Option<&PlanRef>) -> Result<()> {
        let Some(plan) = plan else {
            return Ok(());
        };
        if self.seen.load(Ordering::Acquire) >= plan.revision {
            return Ok(());
        }
        let _call = wait(INIT, "wait_for_calls", self.write_calls("init")).await;
        // Another call may have applied it meanwhile.
        if self.seen.load(Ordering::Acquire) < plan.revision
            && !self.apply_plan(ctx, &plan.repo_id).await?
        {
            bail!("the configuration removed installation {}", self.id);
        }
        Ok(())
    }

    /// Applies the repository's plan before the installation does something of its own accord, a
    /// timer or a waiting event. Returns whether it is still installed.
    async fn ask_plan(&self, ctx: &Ctx<Self>) -> Result<bool> {
        let _call = self.write_calls("init").await;
        match self.spec(ctx).await? {
            Some(spec) => self.apply_plan(ctx, &spec.repo_id).await,
            None => Ok(false),
        }
    }

    /// Makes the installation what the plan of repository `repo_id` says. The caller holds the
    /// write lock. Returns whether it is installed.
    async fn apply_plan(&self, ctx: &Ctx<Self>, repo_id: &str) -> Result<bool> {
        let repo = crate::clients::existing_repo_handle(&ctx.client()?, repo_id)?;
        let asked = repo.send(PlanQuery {
            installation_id: self.id.clone(),
        });
        let Some(entry) = step(INIT, "ask_repository", asked).await? else {
            return Ok(false);
        };
        let (revision, registrations) = (entry.revision, entry.registrations);
        let spec = entry.spec;
        self.ensure_query_only_clean(ctx).await?;
        let current = step(INIT, "read_installation", self.spec(ctx)).await?;
        let disabled = self.disabled(ctx).await?;
        if current.as_ref() == Some(&spec)
            && !disabled
            && self.seen.load(Ordering::Acquire) == revision
        {
            return Ok(true);
        }
        let extensions = &services()?.extensions;
        let loaded = step(
            INIT,
            "load_package",
            extensions.load(&spec.extension_id, &spec.version, &spec.digest),
        )
        .await?;
        self.outbox.set_repo(spec.repo_id.clone());
        self.outbox.set_project(
            spec.project
                .as_ref()
                .map_or_else(String::new, |project| project.name.clone()),
        );
        let project_json = spec
            .project
            .as_ref()
            .map(serde_json::to_string)
            .transpose()?;
        if (disabled || current.is_none()) && !entry.sources.is_empty() {
            // Wakes the actor to fetch the history, whatever becomes of the call that got here.
            // The run it starts waits until this is committed.
            self.wake_at(ctx, crate::sql::now_ms()).await?;
        }
        let limits = loaded.package.manifest.limits_for(CallEntry::Init);
        let tx = step(
            INIT,
            "begin_transaction",
            self.begin_call_tx(ctx, "ext_init", limits),
        )
        .await?;

        // A new package (or none yet) runs its migrations and `init` atomically inside `tx`,
        // as does one installed again, whose timers were lost while it was disabled;
        // a configuration change alone updates only `_tartan_installation`.
        let staged = if disabled
            || current.as_ref().map(|c| c.digest.as_str()) != Some(spec.digest.as_str())
        {
            let sql = self.tx_sql(ctx, tx.clone());
            let migrations = apply_migrations(sql.as_ref(), &loaded.package.migrations);
            if let Err(error) = step(INIT, "migrate", migrations).await {
                let _ = tx.rollback().await;
                return Err(error);
            }
            let env = self.environment(&spec, &loaded, CallEntry::Init, sql);
            let outcome = match step(INIT, "call_init", loaded.component.init(env)).await {
                Ok(outcome) => outcome,
                Err(error) => {
                    let _ = tx.rollback().await;
                    return Err(error);
                }
            };
            if let Err(error) = outcome.result {
                let _ = tx.rollback().await;
                let CallReply::Failed { kind, message, .. } = failed(error) else {
                    unreachable!("failed() returns Failed");
                };
                bail!("{} init failed ({kind}): {message}", spec.extension_id);
            }
            let prepared = match self.prepare_effects(
                &spec,
                &loaded.package.manifest,
                None,
                outcome.effects,
            ) {
                Ok(prepared) => prepared,
                Err(error) => {
                    let _ = tx.rollback().await;
                    return Err(error);
                }
            };
            let staging = self.stage_effects_in_tx(&tx, &spec, prepared);
            match step(INIT, "stage_effects", staging).await {
                Ok(staged) => Some(staged),
                Err(error) => {
                    let _ = tx.rollback().await;
                    return Err(error.into());
                }
            }
        } else {
            None
        };

        if let Err(error) = tx
            .execute(
                "INSERT OR REPLACE INTO _tartan_installation
                 (id, extension_id, version, digest, config, org_id, repo_id, path, disabled,
                  project, revision, registrations)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, 0, ?, ?, ?)",
                Some(vec![
                    param_text(spec.installation_id.as_str()),
                    param_text(spec.extension_id.as_str()),
                    param_text(spec.version.as_str()),
                    param_text(spec.digest.as_str()),
                    param_text(spec.config.as_str()),
                    param_text(spec.parent_id.as_str()),
                    param_text(spec.repo_id.as_str()),
                    param_text(spec.path.as_str()),
                    crate::sql::param_optional_text(project_json),
                    param_integer(revision),
                    param_text(serde_json::to_string(&registrations)?),
                ]),
            )
            .await
        {
            let _ = tx.rollback().await;
            return Err(error);
        }
        if disabled || current.is_none() {
            let started = inbox::start_over(&tx, &entry.sources, repo_id).await;
            if let Err(error) = started {
                let _ = tx.rollback().await;
                return Err(error);
            }
        }
        if let Err(error) = step(INIT, "commit", tx.commit()).await {
            let _ = tx.rollback().await;
            return Err(error);
        }
        self.seen.store(revision, Ordering::Release);
        if let Some(staged) = staged {
            step(
                INIT,
                "finish_effects",
                self.finish_committed_effects(ctx, staged),
            )
            .await?;
        }
        // An enabled installation's issues count again, and its repository may only now know it.
        rollup::set_active(ctx.sql(), true).await?;
        push_open_issues_later(ctx, &self.id);
        Ok(true)
    }
}

impl Handler<Apply> for Extension {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: Apply) -> Result<()> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "extension", Apply::NAME, async move {
            self.keep_up(&ctx, Some(&action.plan)).await
        })
        .await
    }
}

impl Handler<Disable> for Extension {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: Disable) -> Result<()> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "extension", Disable::NAME, async move {
            let _call = self.write_calls("disable").await;
            let removed = action.plan.as_ref().map(|plan| plan.revision);
            if removed.is_some_and(|removed| self.seen.load(Ordering::Acquire) > removed) {
                return Ok(());
            }
            self.seen.store(NEVER, Ordering::Release);
            self.ensure_query_only_clean(&ctx).await?;
            ctx.sql()
                .execute("UPDATE _tartan_installation SET disabled = 1", None)
                .await?;
            ctx.sql()
                .execute("DELETE FROM _tartan_timers WHERE opening IS NULL", None)
                .await?;
            branch_updates::forget_all(&ctx).await?;
            self.forget_deploy_keys(&ctx).await?;
            // A removed installation's issues no longer count toward its repository.
            if !rollup::counted(ctx.sql()).await?
                && let Some(spec) = self.spec(&ctx).await?
            {
                count_from_log(&ctx, &self.id, &spec.extension_id).await?;
            }
            if rollup::set_active(ctx.sql(), false).await? {
                push_open_issues_later(&ctx, &self.id);
            }
            Ok(())
        })
        .await
    }
}

impl Handler<Destroy> for Extension {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, _action: Destroy) -> Result<()> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "extension", Destroy::NAME, async move {
            // Waits for a call in progress, so none is cut short.
            let _call = self.write_calls("destroy").await;
            if let Err(error) = self.forget_deploy_keys(&ctx).await {
                tracing::error!(installation = %self.id, error = %format!("{error:#}"),
                    "deploy keys were not deleted");
            }
            ctx.destroy()
        })
        .await
    }
}

impl Handler<PushOpenIssues> for Extension {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, _action: PushOpenIssues) -> Result<()> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "extension", PushOpenIssues::NAME, async move {
            push_open_issues_later(&ctx, &self.id);
            Ok(())
        })
        .await
    }
}

/// Project only the explicit notification text and the entity reference.
/// System events and timers have no viewer and cannot address an inbox.
fn inbox_notice(envelope: &Value, viewer: &Caller, spec: &InstallationSpec) -> Option<Value> {
    let payload = envelope.get("data")?;
    let notify = payload.get("notify")?.as_array()?;
    let summary = payload.get("summary")?.as_str()?.trim();
    if summary.is_empty() || notify.is_empty() {
        return None;
    }
    let actor = match viewer.kind {
        CallerKind::User => viewer.id.as_str(),
        CallerKind::Agent => viewer.on_behalf_of.as_deref()?,
        CallerKind::Ext => return None,
    };
    if !tartan_identity_api::is_account_id(actor) {
        return None;
    }
    let recipients: Vec<_> = notify
        .iter()
        .filter_map(Value::as_str)
        .filter(|id| tartan_identity_api::is_account_id(id) && *id != actor)
        .take(crate::actors::inbox::NOTIFY_MAX)
        .collect();
    if recipients.is_empty() {
        return None;
    }
    Some(json!({
        "notify": recipients,
        "actor": actor,
        "extension": spec.extension_id,
        "project": spec.project.as_ref().map(|p| &p.name),
        "id": envelope["subject"]["id"].as_str().filter(|s| s.len() <= 128),
        "summary": summary.chars().take(320).collect::<String>(),
    }))
}

/// A notice for everybody who holds one of the extension's own permissions, which the event
/// names in `notifyHolders`. It needs no caller, so events and timers can ask for it, and it
/// names none: the people it is for are to act on it, whoever caused it.
fn holders_notice(envelope: &Value, spec: &InstallationSpec, manifest: &Manifest) -> Option<Value> {
    let payload = envelope.get("data")?;
    let permission = payload.get("notifyHolders")?.as_str()?;
    let summary = payload.get("summary")?.as_str()?.trim();
    if summary.is_empty() || !manifest.access.contains_key(permission) {
        return None;
    }
    let area = tartan_config::access::extension_area(&spec.extension_id);
    Some(json!({
        "holders": format!("{area}.{permission}"),
        "extension": spec.extension_id,
        "project": spec.project.as_ref().map(|p| &p.name),
        "id": envelope["subject"]["id"].as_str().filter(|s| s.len() <= 128),
        "summary": summary.chars().take(320).collect::<String>(),
    }))
}

/// The open-issue row an extension event carries, if it is an issue snapshot: `issue.created`
/// or `issue.updated` with the issue's `number`, `state` and `version`. `kind` is the event
/// type, with or without the extension's `x.<extension id>.` prefix.
fn issue_count(extension_id: &str, kind: &str, data: &Value) -> Option<ChildCount> {
    let own = kind
        .strip_prefix("x.")
        .and_then(|rest| rest.strip_prefix(extension_id))
        .and_then(|rest| rest.strip_prefix('.'))
        .unwrap_or(kind);
    if own != "issue.created" && own != "issue.updated" {
        return None;
    }
    let number = match &data["number"] {
        Value::Number(number) => number.to_string(),
        Value::String(number) => number.clone(),
        _ => return None,
    };
    let open = match data["state"].as_str()? {
        "open" => 1,
        _ => 0,
    };
    Some(ChildCount {
        child: number,
        count: open,
        version: data["version"].as_u64()?,
    })
}

/// Counts an installation's open issues from its whole event log: the first count, for an
/// installation that has issues from before counts were kept.
async fn count_from_log(ctx: &Ctx<Extension>, id: &str, extension_id: &str) -> Result<()> {
    let source = format!("extension:{id}");
    let mut rows = std::collections::BTreeMap::<String, ChildCount>::new();
    let mut after = 0;
    loop {
        let events = read(ctx.sql(), &source, after, crate::event_log::READ_LIMIT).await?;
        let Some(last) = events.last().map(|event| event.seq) else {
            break;
        };
        for event in &events {
            if let Some(row) = issue_count(extension_id, &event.kind, &event.data["data"]) {
                let newer = rows
                    .get(&row.child)
                    .is_none_or(|known| row.version > known.version);
                if newer {
                    rows.insert(row.child.clone(), row);
                }
            }
        }
        after = last;
    }
    rollup::record(ctx.sql(), rows.into_values().collect()).await?;
    Ok(())
}

/// Reports the installation's open-issue total to its repository in the background, counting
/// the log first if it was never counted, and retrying on failure.
fn push_open_issues_later(ctx: &Ctx<Extension>, id: &str) {
    let (ctx, id) = (ctx.clone(), id.to_owned());
    ctx.clone().wait_until(async move {
        if let Err(error) = push_open_issues(&ctx, &id).await {
            tracing::warn!(installation = %id, %error, "could not report open issues; retrying");
            rollup::schedule_retry(&ctx, &id).await;
        }
    });
}

async fn push_open_issues(ctx: &Ctx<Extension>, id: &str) -> Result<()> {
    let installation = ctx
        .sql()
        .query(
            "SELECT extension_id, repo_id FROM _tartan_installation",
            None,
        )
        .await?;
    // An installation not yet initialized has nothing to count and no repository; Init
    // starts it again.
    let Some(row) = installation.rows.first() else {
        return Ok(());
    };
    let (extension_id, repo_id) = (text(row, 0)?, text(row, 1)?);
    if !rollup::counted(ctx.sql()).await? {
        count_from_log(ctx, id, &extension_id).await?;
    }
    let Some(report) = rollup::pending(ctx.sql(), id).await? else {
        return Ok(());
    };
    let version = report.version;
    ctx.client()?
        .get_typed::<crate::Repo>(
            crate::actors::REPO,
            [repo_id.as_str()],
            rivetkit::client::GetOptions::default(),
        )?
        .send(report)
        .await?;
    rollup::mark_reported(ctx.sql(), version).await
}

/// The resolver's mode, for `person` nodes.
fn resolver_mode() -> tartan_atproto::Mode {
    services()
        .map(|services| services.resolver.mode())
        .unwrap_or_default()
}

/// Parses an extension's JSON result into a [`CallReply`].
fn parse_json_reply(result: Result<String, ExtensionError>) -> CallReply {
    match result {
        Ok(json) => match serde_json::from_str(&json) {
            Ok(value) => CallReply::Ok(value),
            Err(_) => CallReply::Failed {
                kind: CallErrorKind::Internal,
                stale_pin: false,
                message: "the extension returned a result that is not JSON".to_owned(),
            },
        },
        Err(error) => failed(error),
    }
}

/// A `render` reply whose `tartan-ui@2` document the host accepts (spec:
/// extension-contributions), else `internal`.
fn checked_document(reply: CallReply, contributes: &Contributes) -> CallReply {
    let CallReply::Ok(mut value) = reply else {
        return reply;
    };
    match crate::ui_check::check_document(&mut value, resolver_mode(), contributes) {
        Ok(()) => CallReply::Ok(value),
        Err(message) => refused_ui(message),
    }
}

/// An `on-action` reply whose action result the host accepts, else `internal`.
fn checked_action_result(reply: CallReply, contributes: &Contributes) -> CallReply {
    let CallReply::Ok(mut value) = reply else {
        return reply;
    };
    match crate::ui_check::check_action_result(&mut value, resolver_mode(), contributes) {
        Ok(()) => CallReply::Ok(value),
        Err(message) => refused_ui(message),
    }
}

fn refused_ui(message: String) -> CallReply {
    CallReply::Failed {
        kind: CallErrorKind::Internal,
        stale_pin: false,
        message: format!("the extension returned invalid tartan-ui: {message}"),
    }
}

fn refusal(kind: CallErrorKind, message: String) -> CallReply {
    CallReply::Failed {
        kind,
        stale_pin: false,
        message,
    }
}

/// `denied` unless `held` has `needed`, or a permission of `allow`.
fn lacks(held: &Held, needed: Right, allow: &[String], what: &str) -> Option<CallReply> {
    if held.allows(needed, allow) {
        return None;
    }
    Some(refusal(
        CallErrorKind::Denied,
        format!("{what} needs the {} right", needed.as_str()),
    ))
}

/// Whether `rights` let nobody change anything.
fn reads_only(rights: &[String]) -> bool {
    use tartan_config::access::{BUILDS_READ, REPOSITORY_READ};
    rights
        .iter()
        .all(|name| [Right::Read.as_str(), REPOSITORY_READ, BUILDS_READ].contains(&name.as_str()))
}

/// What somebody needs to use what `allow` opens in the extension of `manifest`, for them.
fn takes(manifest: &Manifest, allow: &[String]) -> String {
    let area = tartan_config::access::extension_area(&manifest.id);
    let mut names: Vec<String> = allow
        .iter()
        .map(|name| {
            if name.contains('.') {
                name.clone()
            } else {
                format!("{area}.{name}")
            }
        })
        .collect();
    if names.is_empty() {
        names.push(format!("{area}.{FALLBACK_PERMISSION}"));
    }
    format!(
        "a forge owner, or {} in the repository's access",
        names.join(" or ")
    )
}

impl Handler<CallTool> for Extension {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: CallTool) -> Result<CallReply> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "extension", CallTool::NAME, async move {
            self.handle_call_tool(ctx, action, Vec::new(), Nesting::Outer)
                .await
        })
        .await
    }
}

impl Handler<CallToolNested> for Extension {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: CallToolNested) -> Result<CallReply> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "extension", CallToolNested::NAME, async move {
            let nesting = if action.read_only {
                Nesting::ReadOnly
            } else {
                Nesting::Nested
            };
            self.handle_call_tool(ctx, action.call, action.call_stack, nesting)
                .await
        })
        .await
    }
}

impl Handler<Render> for Extension {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: Render) -> Result<CallReply> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "extension", Render::NAME, async move {
            self.keep_up(&ctx, action.plan.as_ref()).await?;
            let _call = self.read_calls("render").await;
            let (spec, loaded) = self.installed(&ctx).await?;
            let contributes = &loaded.package.manifest.contributes;
            let Some(target) = contributes.render_target(&action.contribution) else {
                return Ok(refusal(
                    CallErrorKind::NotFound,
                    format!(
                        "{} contributes no page or slot {:?}",
                        spec.extension_id, action.contribution
                    ),
                ));
            };
            let held = Held::new(&action.rights, &loaded.package.manifest);
            if let Some(denied) = lacks(&held, target.right, &target.allow, &target.contribution) {
                return Ok(denied);
            }
            let context =
                match view_context(&spec, Some(&target), &action.context, &action.viewer, &held) {
                    Ok(context) => context,
                    Err(reply) => return Ok(reply),
                };
            let mut env =
                self.environment(&spec, &loaded, CallEntry::Render, self.read_only_sql(&ctx));
            env.caller = self.caller(
                &ctx,
                &spec,
                &loaded,
                &action.viewer,
                read_rights(),
                Vec::new(),
            );
            env.git = self.git(&ctx, &spec, &loaded, None);
            env.builds = self.builds(&ctx, &spec, &loaded, Starter::Nobody);
            let outcome = loaded
                .component
                .render(env, &target.renderer, &context, &action.props.to_string())
                .await?;
            let reply = parse_json_reply(outcome.result);
            Ok(checked_document(reply, contributes))
        })
        .await
    }
}

impl Handler<Act> for Extension {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: Act) -> Result<CallReply> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "extension", Act::NAME, async move {
            self.keep_up(&ctx, action.plan.as_ref()).await?;
            let _call = self.write_calls("act").await;
            let (spec, loaded) = self.installed(&ctx).await?;
            let contributes = &loaded.package.manifest.contributes;
            let Some(declared) = contributes.action(&action.action) else {
                return Ok(refusal(
                    CallErrorKind::NotFound,
                    format!(
                        "{} declares no action {:?}",
                        spec.extension_id, action.action
                    ),
                ));
            };
            let held = Held::new(&action.rights, &loaded.package.manifest);
            if let Some(denied) = lacks(
                &held,
                declared.right,
                &declared.allow,
                &format!("action {}", declared.id),
            ) {
                return Ok(denied);
            }
            if let Some(schema) = &declared.input
                && let Err(problem) = check_input(schema, &action.payload)
            {
                return Ok(refusal(CallErrorKind::Invalid, problem));
            }
            let target = match &action.contribution {
                Some(id) => match contributes.render_target(id) {
                    Some(target) => Some(target),
                    None => {
                        return Ok(refusal(
                            CallErrorKind::NotFound,
                            format!("{} contributes no page or slot {id:?}", spec.extension_id),
                        ));
                    }
                },
                None => None,
            };
            let context = match view_context(
                &spec,
                target.as_ref(),
                &action.context,
                &action.viewer,
                &held,
            ) {
                Ok(context) => context,
                Err(reply) => return Ok(reply),
            };
            let limits = loaded.package.manifest.limits_for(CallEntry::Action);
            let tx = self.begin_call_tx(&ctx, "ext_act", limits).await?;
            let mut env = self.environment(
                &spec,
                &loaded,
                CallEntry::Action,
                self.tx_sql(&ctx, tx.clone()),
            );
            env.caller = self.caller(
                &ctx,
                &spec,
                &loaded,
                &action.viewer,
                action.rights.clone(),
                Vec::new(),
            );
            let git_grant = GitGrant {
                viewer: &action.viewer,
                held: &held,
            };
            env.git = self.git(&ctx, &spec, &loaded, Some(&git_grant));
            env.statements = attestations::allowed(&loaded.package.manifest.permissions);
            env.builds = self.builds(&ctx, &spec, &loaded, Starter::Person(&git_grant));
            let by = CalledBy {
                viewer: &action.viewer,
                rights: &action.rights,
            };
            let outcome = match loaded
                .component
                .on_action(env, &action.action, &action.payload.to_string(), &context)
                .await
            {
                Ok(outcome) => outcome,
                Err(error) => {
                    let _ = tx.rollback().await;
                    return Err(error);
                }
            };
            let reply = checked_action_result(parse_json_reply(outcome.result), contributes);
            if !matches!(reply, CallReply::Ok(_)) {
                let _ = tx.rollback().await;
                return Ok(reply);
            }
            let prepared = match self.prepare_effects(
                &spec,
                &loaded.package.manifest,
                Some(by),
                outcome.effects,
            ) {
                Ok(prepared) => prepared,
                Err(error) => {
                    let _ = tx.rollback().await;
                    return Err(error);
                }
            };
            let staged = match self.stage_effects_in_tx(&tx, &spec, prepared).await {
                Ok(staged) => staged,
                Err(error) => {
                    let _ = tx.rollback().await;
                    return Err(error.into());
                }
            };
            if let Err(error) = tx.commit().await {
                let _ = tx.rollback().await;
                return Err(error);
            }
            self.finish_committed_effects(&ctx, staged).await?;
            Ok(reply)
        })
        .await
    }
}

impl Handler<Badges> for Extension {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: Badges) -> Result<CallReply> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "extension", Badges::NAME, async move {
            self.keep_up(&ctx, action.plan.as_ref()).await?;
            let _call = self.read_calls("badges").await;
            let (spec, loaded) = self.installed(&ctx).await?;
            let contributes = &loaded.package.manifest.contributes;
            if !contributes.has_badges() {
                return Ok(CallReply::Ok(json!({})));
            }
            let held = Held::new(&action.rights, &loaded.package.manifest);
            let context =
                match view_context(&spec, None, &ViewContext::default(), &action.viewer, &held) {
                    Ok(context) => context,
                    Err(reply) => return Ok(reply),
                };
            let mut env =
                self.environment(&spec, &loaded, CallEntry::Badges, self.read_only_sql(&ctx));
            env.caller = self.caller(
                &ctx,
                &spec,
                &loaded,
                &action.viewer,
                read_rights(),
                Vec::new(),
            );
            let outcome = loaded.component.badges(env, &context).await?;
            Ok(match parse_json_reply(outcome.result) {
                CallReply::Ok(Value::Object(values)) => {
                    let declared: Vec<&str> = contributes
                        .slots
                        .iter()
                        .filter_map(|s| s.badge.as_deref())
                        .collect();
                    let kept = values
                        .into_iter()
                        .filter(|(key, value)| {
                            declared.contains(&key.as_str())
                                && (value.is_number()
                                    || value.is_null()
                                    || value.as_str().is_some_and(|s| s.chars().count() <= 16))
                        })
                        .collect();
                    CallReply::Ok(Value::Object(kept))
                }
                CallReply::Ok(_) => refusal(
                    CallErrorKind::Internal,
                    "badges returns an object".to_owned(),
                ),
                failed => failed,
            })
        })
        .await
    }
}

impl Handler<ReadEvents> for Extension {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: ReadEvents) -> Result<Vec<Envelope>> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "extension", ReadEvents::NAME, async move {
            read(ctx.sql(), &self.outbox_source(), action.after, action.limit).await
        })
        .await
    }
}

impl Handler<ReadRecentEvents> for Extension {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        action: ReadRecentEvents,
    ) -> Result<Vec<Envelope>> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "extension", ReadRecentEvents::NAME, async move {
            read_recent(
                ctx.sql(),
                &self.outbox_source(),
                action.before,
                action.limit,
            )
            .await
        })
        .await
    }
}

impl Handler<PullEvents> for Extension {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: PullEvents) -> Result<Pulled> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "extension", PullEvents::NAME, async move {
            self.outbox.pull(&ctx, action).await
        })
        .await
    }
}

impl Handler<Flush> for Extension {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, _action: Flush) -> Result<()> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "extension", Flush::NAME, async move {
            self.outbox.flush(&ctx, SubscriberSource::Forge).await
        })
        .await
    }
}

/// The project an installation's row records, as JSON.
fn project_of(stored: Option<String>) -> Result<Option<crate::actors::installations::ProjectRef>> {
    stored
        .map(|json| serde_json::from_str(&json))
        .transpose()
        .map_err(Into::into)
}

/// A forge event as the extension world describes it.
fn to_extension_event(envelope: &Envelope, spec: &InstallationSpec) -> tartan_extensions::Event {
    tartan_extensions::Event {
        id: envelope.id.clone(),
        seq: envelope.seq,
        kind: envelope.kind.clone(),
        source: envelope.source.clone(),
        node: spec.repo_id.clone(),
        repo: Some(spec.repo_id.clone()),
        subject: None,
        actor: ExtensionActor {
            kind: ActorKind::System,
            id: "tartan".to_owned(),
            on_behalf_of: None,
        },
        caused_by: None,
        correlation: None,
        time_ms: u64::try_from(envelope.at_ms).unwrap_or_default(),
        depth: 0,
        shadow: false,
        data: envelope.data.to_string(),
    }
}

/// Where an installation is, as extensions read it.
fn installed_at(spec: &InstallationSpec) -> String {
    json!({"repositoryPath": spec.path, "repositoryId": spec.repo_id, "project": spec.project})
        .to_string()
}

/// The context of a call: the installation's repository and the principal calling.
fn slot_context(spec: &InstallationSpec, viewer: &Caller) -> SlotContext {
    SlotContext {
        slot: None,
        contribution: None,
        node: spec.repo_id.clone(),
        repo: Some(spec.repo_id.clone()),
        git_ref: None,
        path: None,
        entity: None,
        viewer: Some(viewer.to_extension()),
        rights: Vec::new(),
        route: Vec::new(),
        mode: InstallMode::Enforce,
        // Extension links must come from the installed path, never a caller's view props.
        extra: Some(call_extra(spec, viewer)),
    }
}

/// The `extra` of a call: where the installation is, and how the caller signed in.
fn call_extra(spec: &InstallationSpec, viewer: &Caller) -> String {
    let mut extra = json!({"repositoryPath": spec.path, "project": spec.project});
    if spec.extension_id == "pulls.tartan.rawkode.academy" && crate::provenance::enabled() {
        extra["agentNotes"] = json!(true);
    }
    if let Some(signed_in) = viewer.signed_in {
        extra["signedIn"] = json!(signed_in);
    }
    extra.to_string()
}

/// Gives `context` the caller's rights and, in `extra`, their role (design D4): `owner` for
/// those who may do everything in the extension, `participant`, or `reader`.
fn grant(context: &mut SlotContext, held: &Held) {
    context.rights = held.rights();
    let role = if held.allows(Right::Write, &[]) {
        "owner"
    } else if held.allows(Right::Participate, &[]) {
        "participant"
    } else {
        "reader"
    };
    let mut extra = context
        .extra
        .as_deref()
        .and_then(|extra| serde_json::from_str::<Value>(extra).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| serde_json::json!({}));
    extra["role"] = serde_json::json!(role);
    context.extra = Some(extra.to_string());
}

/// The context of a `render`, `on-action` or `badges` call for `target` (none: no view), from
/// what the web says the view shows, keeping only what the target's slot provides: the page
/// route's parameters, the ref, the path (which must match a `file.renderer` glob) and the
/// entity (whose kind must be the slot's).
fn view_context(
    spec: &InstallationSpec,
    target: Option<&RenderTarget>,
    view: &ViewContext,
    viewer: &Caller,
    held: &Held,
) -> Result<SlotContext, CallReply> {
    let mut context = slot_context(spec, viewer);
    grant(&mut context, held);
    let Some(target) = target else {
        return Ok(context);
    };
    let slot = Slot::parse(&target.slot).map_err(|e| refusal(CallErrorKind::Internal, e))?;
    context.slot = Some(target.slot.clone());
    context.contribution = Some(target.contribution.clone());
    if slot.provides(ContextField::Route) {
        let pattern = target.route.as_deref().unwrap_or_default();
        let path = view.route.as_deref().unwrap_or_default().trim_matches('/');
        context.route = match_route(pattern, path).ok_or_else(|| {
            refusal(
                CallErrorKind::NotFound,
                format!(
                    "page {} has no route {path:?} ({pattern:?})",
                    target.contribution
                ),
            )
        })?;
    }
    let required = |value: &Option<String>, what: &str| {
        value
            .clone()
            .filter(|v| !v.is_empty() && v.len() <= 1024)
            .ok_or_else(|| {
                refusal(
                    CallErrorKind::Invalid,
                    format!("slot {} needs the view's {what}", slot.spec.name),
                )
            })
    };
    if slot.provides(ContextField::GitRef) {
        context.git_ref = Some(required(&view.git_ref, "ref")?);
    }
    if slot.provides(ContextField::Path) {
        let path = required(&view.path, "path")?;
        if slot.spec.name == "file.renderer"
            && let Some(pattern) = &slot.parameter
            && !tartan_extensions::contributions::glob_matches(pattern, &path)
        {
            return Err(refusal(
                CallErrorKind::NotFound,
                format!("{} does not render {path:?}", target.contribution),
            ));
        }
        context.path = Some(path);
    }
    if slot.provides(ContextField::Entity) {
        let entity = view.entity.clone().ok_or_else(|| {
            refusal(
                CallErrorKind::Invalid,
                format!("slot {} needs the view's entity", slot.spec.name),
            )
        })?;
        let kind = match slot.spec.name {
            "change.panel" => Some("change"),
            _ => slot.parameter.as_deref(),
        };
        if kind.is_some_and(|kind| kind != entity.kind) {
            return Err(refusal(
                CallErrorKind::Invalid,
                format!(
                    "slot {} shows {} entities, not {:?}",
                    target.slot,
                    kind.unwrap_or_default(),
                    entity.kind
                ),
            ));
        }
        context.entity = Some(EntityRef {
            kind: entity.kind,
            id: entity.id,
        });
    }
    Ok(context)
}

fn failed(error: ExtensionError) -> CallReply {
    let (kind, message) = CallErrorKind::from_guest(error);
    refusal(kind, message)
}

/// One view of a pinned tool declaration for authorization and execution.
/// Legacy tools without a declaration keep the write-only fallback.
struct ToolContract<'a> {
    right: Right,
    allow: Vec<String>,
    read_only: bool,
    input: Option<&'a Value>,
}

impl<'a> ToolContract<'a> {
    fn resolve(tool: Option<&'a Value>) -> Self {
        Self {
            right: tool.map_or(Right::Write, Right::tool_access),
            allow: tool.map(Contributes::tool_allow).unwrap_or_default(),
            read_only: tool.is_some_and(Contributes::tool_reads_only),
            input: tool.and_then(|entry| entry.get("input")),
        }
    }

    fn validate(&self, args: &Value) -> Result<(), String> {
        self.input
            .map_or(Ok(()), |schema| check_input(schema, args))
    }
}

/// The rights of a read-only call: renders and badges.
fn read_rights() -> Vec<String> {
    vec!["read".to_owned()]
}

/// Whether an extension-emitted event type is dot-separated lowercase tokens.
fn valid_event_kind(kind: &str) -> bool {
    !kind.is_empty()
        && kind.len() <= 100
        && kind.split('.').all(|token| {
            !token.is_empty()
                && token
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        })
}

/// Validates a timer's key and timestamp against host caps.
fn validate_timer(key: &str, at_ms: u64, now_ms: i64) -> Result<i64> {
    if key.is_empty() || key.len() > MAX_TIMER_KEY_BYTES {
        bail!("invalid timer key length");
    }
    let at_ms = i64::try_from(at_ms).map_err(|_| anyhow!("timer timestamp exceeds i64::MAX"))?;
    let max_at_ms = now_ms.saturating_add(MAX_TIMER_HORIZON_MS);
    if at_ms > max_at_ms {
        bail!("timer timestamp exceeds maximum horizon");
    }
    Ok(at_ms)
}

/// Checks whether invoking `target_installation_id` would form a self-call or cycle with
/// `caller_installation_id` / `call_stack`.
fn check_target_cycle(
    caller_installation_id: &str,
    call_stack: &[String],
    extension: &str,
    target_installation_id: &str,
) -> Result<(), ExtensionError> {
    if target_installation_id == caller_installation_id
        || call_stack.iter().any(|id| id == target_installation_id)
    {
        return Err(ExtensionError::Denied(format!(
            "cyclic extension call to {extension} ({target_installation_id})"
        )));
    }
    Ok(())
}

/// Pre-RPC validation for an extension-to-extension call (rights, permissions, repo scope,
/// depth limit, self-call detection, and JSON args).
#[allow(clippy::too_many_arguments)]
fn check_outbound_call(
    caller_extension_id: &str,
    caller_repo_id: &str,
    allowed: &Value,
    rights: &[String],
    call_stack: &[String],
    extension: &str,
    repo: Option<&str>,
    tool: &str,
    args: &str,
) -> Result<(String, Value), ExtensionError> {
    if Right::set(rights).is_empty() {
        return Err(ExtensionError::Denied(
            "no rights for extension calls".to_owned(),
        ));
    }
    if call_stack.len() >= MAX_CALL_DEPTH {
        return Err(ExtensionError::Denied(format!(
            "maximum extension call depth ({MAX_CALL_DEPTH}) exceeded"
        )));
    }
    let permitted = allowed[extension]
        .as_array()
        .is_some_and(|tools| tools.iter().any(|t| t == tool));
    if !permitted {
        return Err(ExtensionError::Denied(format!(
            "permissions.calls does not allow {extension} {tool}"
        )));
    }
    let Some(repo_id) = repo else {
        return Err(ExtensionError::Invalid(
            "repo is required: the caller's repository id".to_owned(),
        ));
    };
    if repo_id != caller_repo_id {
        return Err(ExtensionError::Denied(
            "an installation may only call into its own repository".to_owned(),
        ));
    }
    if extension == caller_extension_id {
        return Err(ExtensionError::Denied(format!(
            "cyclic extension call: {extension} cannot call itself"
        )));
    }
    let Ok(args) = serde_json::from_str::<Value>(args) else {
        return Err(ExtensionError::Invalid("args is not JSON".to_owned()));
    };
    Ok((repo_id.to_owned(), args))
}

/// Serves an installation's `calls` import: checks its manifest's `permissions.calls`, cycle and
/// depth bounds, and that the target is on the caller's own repository, then calls the target
/// installation's tool as the same principal. A project without the extension reads from the
/// repository's installation of it.
struct InstallationCaller {
    client: rivetkit::client::Client,
    /// The repository's pool, which its installations' actors run in.
    pool: Option<String>,
    /// The caller's installation id (for cycle detection).
    caller_installation_id: String,
    /// The caller's extension id (for fast self-call rejection).
    caller_extension_id: String,
    /// The caller's repository, the only one it may call into.
    repo_id: String,
    /// The caller's project (`""`: the repository's own installations), whose installations
    /// its calls reach.
    project: String,
    /// `permissions.calls`: extension id to the tools it may call.
    allowed: Value,
    // Snapshotted with the caller's permissions, never taken from guest arguments.
    reads: Vec<ReadContract>,
    viewer: Caller,
    /// The rights of the call it serves, which every nested call is checked against.
    rights: Vec<String>,
    /// Active installation ids in the current call chain.
    call_stack: Vec<String>,
}

#[async_trait]
impl ToolCaller for InstallationCaller {
    async fn call(
        &self,
        extension: &str,
        repo: Option<&str>,
        tool: &str,
        args: &str,
    ) -> Result<Result<String, ExtensionError>> {
        use rivetkit::client::GetOptions;

        let (repo_id, args) = match check_outbound_call(
            &self.caller_extension_id,
            &self.repo_id,
            &self.allowed,
            &self.rights,
            &self.call_stack,
            extension,
            repo,
            tool,
            args,
        ) {
            Ok(checked) => checked,
            Err(error) => return Ok(Err(error)),
        };

        let target = self.client.get_typed::<crate::Repo>(
            crate::actors::REPO,
            [repo_id.as_str()],
            GetOptions::default(),
        )?;
        let find = |project: String| {
            target.send(crate::InstallationQuery {
                extension_id: extension.to_owned(),
                project,
            })
        };
        let projection = self
            .reads
            .iter()
            .find(|r| r.extension == extension && r.tool == tool);
        let rights = outbound_rights(&self.rights, projection);
        if rights.is_empty() {
            return Ok(Err(ExtensionError::Denied("read right required".into())));
        }
        let mut installation = find(self.project.clone()).await?;
        let mut read_only = projection.is_some();
        if installation.is_none() && !self.project.is_empty() {
            installation = find(String::new()).await?;
            read_only = true;
        }
        let Some(installation) = installation else {
            return Ok(Err(ExtensionError::NotFound(format!(
                "{extension} on repository {repo_id}"
            ))));
        };
        if let Err(error) = check_target_cycle(
            &self.caller_installation_id,
            &self.call_stack,
            extension,
            &installation.installation_id,
        ) {
            return Ok(Err(error));
        }
        let plan = installation.plan(&repo_id);
        let target = crate::extension_handle(
            &self.client,
            &installation.installation_id,
            self.pool.clone(),
        )?;
        let reply = target
            .send(CallToolNested {
                call: CallTool {
                    opening: None,
                    plan: Some(plan),
                    pin: None,
                    granted: false,
                    tool: tool.to_owned(),
                    args,
                    viewer: self.viewer.clone(),
                    rights,
                },
                call_stack: self.call_stack.clone(),
                read_only,
            })
            .await?;
        Ok(outbound_reply(projection, reply))
    }
}

// A projection only removes rights. The target also checks its own access
// declaration under its installation lock, including for same-scope reads.
fn outbound_rights(rights: &[String], projection: Option<&ReadContract>) -> Vec<String> {
    if projection.is_none() {
        return rights.to_vec();
    }
    if rights.iter().any(|r| r == "read" || r == "write") {
        read_rights()
    } else {
        Vec::new()
    }
}

fn outbound_reply(
    projection: Option<&ReadContract>,
    reply: CallReply,
) -> Result<String, ExtensionError> {
    match reply {
        CallReply::Ok(value) => match projection {
            Some(read) => read.project(value).ok_or_else(|| {
                ExtensionError::Internal("incompatible extension read result".into())
            }),
            None => Ok(value.to_string()),
        },
        CallReply::Failed { kind, message, .. } => Err(kind.into_guest(message)),
    }
}

async fn ensure_query_only_clean_db(db: &SqliteDb, dirty: &AtomicBool) -> Result<()> {
    if dirty.load(Ordering::Acquire) {
        db.exec("PRAGMA query_only = OFF").await?;
        dirty.store(false, Ordering::Release);
    }
    Ok(())
}

/// Executes a read-only statement inside a non-cancellable spawned task so even if the outer
/// WASM call future is cancelled by a timeout, `PRAGMA query_only = OFF` and `ROLLBACK` always
/// run to completion and never leave the SQLite connection poisoned read-only.
async fn run_read_only_unpoisonable(
    db: SqliteDb,
    dirty: Arc<AtomicBool>,
    query: String,
    params: Vec<SqlValue>,
) -> Result<SqlRows> {
    let handle = tartan_telemetry::spawn_instrumented(async move {
        let transaction = db
            .begin_named_transaction(Some("ext_read_only"), Some(READ_ONLY_TX_TIMEOUT))
            .await?;
        let mut needs_reset = false;
        let outcome = match transaction.exec("PRAGMA query_only = ON").await {
            Ok(_) => {
                needs_reset = true;
                let result = transaction.execute(&query, Some(bind_params(params))).await;
                let reset = transaction.exec("PRAGMA query_only = OFF").await;
                if reset.is_ok() {
                    needs_reset = false;
                }
                match (result, reset) {
                    (Ok(rows), Ok(_)) => Ok(rows),
                    (Err(err), _) => Err(err),
                    (Ok(_), Err(err)) => Err(err),
                }
            }
            Err(error) => Err(error),
        };
        let _ = transaction.rollback().await;
        if needs_reset {
            // Fallback reset directly on the connection in case the transaction expired or
            // aborted before `PRAGMA query_only = OFF` could run inside it.
            if db.exec("PRAGMA query_only = OFF").await.is_err() {
                dirty.store(true, Ordering::Release);
            }
        }
        let result = outcome?;
        Ok::<_, anyhow::Error>(sql_rows(
            &query,
            result.columns,
            result.rows,
            result.changes,
        ))
    });
    handle
        .await
        .map_err(|error| anyhow!("read-only SQL task panicked: {error}"))?
}

/// The installation's database, as the extension host sees it.
enum ActorSql {
    ReadOnly {
        db: SqliteDb,
        query_only_dirty: Arc<AtomicBool>,
    },
    Tx {
        db: SqliteDb,
        tx: Box<SqliteTransaction>,
        query_only_dirty: Arc<AtomicBool>,
    },
}

fn bind_params(params: Vec<SqlValue>) -> Vec<BindParam> {
    params
        .into_iter()
        .map(|value| match value {
            SqlValue::Null => BindParam::Null,
            SqlValue::Integer(v) => BindParam::Integer(v),
            SqlValue::Real(v) => BindParam::Float(v),
            SqlValue::Text(v) => BindParam::Text(v),
            SqlValue::Blob(v) => BindParam::Blob(v),
        })
        .collect()
}

fn sql_rows(
    query: &str,
    columns: Vec<String>,
    rows: Vec<Vec<ColumnValue>>,
    changes: i64,
) -> SqlRows {
    // SQLite's change count is the last write's, so a query reports none of its own.
    let reads_only = check_statement(query, true).is_none();
    SqlRows {
        columns,
        values: rows
            .into_iter()
            .map(|row| row.into_iter().map(from_column).collect())
            .collect(),
        rows_written: if reads_only {
            0
        } else {
            u64::try_from(changes).unwrap_or_default()
        },
    }
}

#[async_trait]
impl SqlBackend for ActorSql {
    async fn exec(&self, query: &str, params: Vec<SqlValue>) -> Result<SqlRows> {
        match self {
            ActorSql::ReadOnly { .. } => bail!("write SQL is not allowed in a read-only call"),
            ActorSql::Tx { tx, .. } => {
                let result = tx.execute(query, Some(bind_params(params))).await?;
                Ok(sql_rows(query, result.columns, result.rows, result.changes))
            }
        }
    }

    async fn exec_read_only(&self, query: &str, params: Vec<SqlValue>) -> Result<SqlRows> {
        match self {
            ActorSql::ReadOnly {
                db,
                query_only_dirty,
            } => {
                run_read_only_unpoisonable(
                    db.clone(),
                    Arc::clone(query_only_dirty),
                    query.to_owned(),
                    params,
                )
                .await
            }
            ActorSql::Tx {
                db,
                tx,
                query_only_dirty,
            } => {
                // Inside an existing write transaction, still enforce `PRAGMA query_only`
                // non-cancellably so even a `WITH ... DELETE` cannot mutate.
                let tx = (**tx).clone();
                let db = db.clone();
                let dirty = Arc::clone(query_only_dirty);
                let query = query.to_owned();
                let handle = tartan_telemetry::spawn_instrumented(async move {
                    let mut needs_reset = false;
                    let outcome = match tx.exec("PRAGMA query_only = ON").await {
                        Ok(_) => {
                            needs_reset = true;
                            let result = tx.execute(&query, Some(bind_params(params))).await;
                            let reset = tx.exec("PRAGMA query_only = OFF").await;
                            if reset.is_ok() {
                                needs_reset = false;
                            }
                            match (result, reset) {
                                (Ok(rows), Ok(_)) => Ok(rows),
                                (Err(err), _) => Err(err),
                                (Ok(_), Err(err)) => Err(err),
                            }
                        }
                        Err(error) => Err(error),
                    };
                    if needs_reset && db.exec("PRAGMA query_only = OFF").await.is_err() {
                        dirty.store(true, Ordering::Release);
                    }
                    let result = outcome?;
                    Ok::<_, anyhow::Error>(sql_rows(
                        &query,
                        result.columns,
                        result.rows,
                        result.changes,
                    ))
                });
                handle
                    .await
                    .map_err(|error| anyhow!("read-only SQL task panicked: {error}"))?
            }
        }
    }

    async fn exec_script(&self, script: &str) -> Result<()> {
        match self {
            ActorSql::ReadOnly { .. } => bail!("exec_script is not allowed in a read-only call"),
            ActorSql::Tx { tx, .. } => {
                tx.exec(script).await?;
                Ok(())
            }
        }
    }
}

fn from_column(value: ColumnValue) -> SqlValue {
    match value {
        ColumnValue::Null => SqlValue::Null,
        ColumnValue::Integer(v) => SqlValue::Integer(v),
        ColumnValue::Float(v) => SqlValue::Real(v),
        ColumnValue::Text(v) => SqlValue::Text(v),
        ColumnValue::Blob(v) => SqlValue::Blob(v),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use tartan_extensions::Contributes;

    use super::*;

    #[test]
    fn pinned_tool_contract_checks_arguments_with_the_action_validator() {
        for access in ["read", "write"] {
            let entry = json!({
                "access":access, "input":{
                    "type":"object", "additionalProperties":false, "required":["limit"],
                    "properties":{"limit":{"type":"integer","minimum":1,"maximum":2}}
                }
            });
            let contract = ToolContract::resolve(Some(&entry));
            assert_eq!(contract.read_only, access == "read");
            assert!(contract.validate(&json!({"limit":2})).is_ok());
            for invalid in [
                json!([]),
                json!({}),
                json!({"limit":0}),
                json!({"limit":3}),
                json!({"limit":"1"}),
                json!({"limit":1, "extra":true}),
            ] {
                assert!(contract.validate(&invalid).is_err(), "{invalid}");
            }
        }
        let legacy = json!({"access":"read"});
        assert!(
            ToolContract::resolve(Some(&legacy))
                .validate(&json!([]))
                .is_ok()
        );
        let undeclared = ToolContract::resolve(None);
        assert_eq!(undeclared.right, Right::Write);
        assert!(undeclared.validate(&Value::Null).is_ok());
    }

    fn spec() -> InstallationSpec {
        InstallationSpec {
            installation_id: "inst".into(),
            extension_id: "x.example".into(),
            version: "1.0.0".into(),
            digest: "d".into(),
            config: "{}".into(),
            parent_id: "org".into(),
            repo_id: "repo".into(),
            path: "acme/web".into(),
            project: None,
        }
    }

    #[test]
    fn a_notice_for_the_holders_of_a_permission_needs_the_extension_to_declare_it() {
        let manifest =
            Manifest::parse(include_bytes!("../../../../extensions/reviews/tartan.json"))
                .expect("a manifest");
        let spec = InstallationSpec {
            extension_id: manifest.id.clone(),
            ..spec()
        };
        let event = |holders: &str, summary: &str| {
            json!({"subject": {"kind": "pull", "id": "7"},
                "data": {"notifyHolders": holders, "summary": summary, "sha": "secret"}})
        };
        assert_eq!(
            holders_notice(&event("approve", " Approve #7 "), &spec, &manifest),
            Some(
                json!({"holders": "reviews.approve", "extension": manifest.id,
                "project": null, "id": "7", "summary": "Approve #7"})
            )
        );
        for (holders, summary) in [
            ("land", "Land it"),
            ("pulls.land", "Land it"),
            ("approve", " "),
        ] {
            assert_eq!(
                holders_notice(&event(holders, summary), &spec, &manifest),
                None
            );
        }
    }

    #[test]
    fn notices_use_the_real_caller_and_scope_and_exclude_private_fields() {
        let account = "acct_01jdzx3v6q8k9m2n4p5r7s8t9w";
        let other = "acct_01jdzx3v6q8k9m2n4p5r7s8t9x";
        let agent = Caller::agent("reviewer", account);
        let mut event = json!({"subject":{"kind":"review","id":"assignment"},
            "data":{"actor":other,"project":"wrong","summary":"Please review",
            "notify":[account,other,"unknown"],"body":"private feedback","url":"https://example.org"}});
        let notice = inbox_notice(&event, &agent, &spec()).expect("notification");
        assert_eq!(
            notice,
            json!({"notify":[other],"actor":account,"extension":"x.example",
            "project":null,"id":"assignment","summary":"Please review"})
        );
        assert!(inbox_notice(&event, &Caller::user("guest"), &spec()).is_none());
        event["data"]["notify"] = json!([account]);
        assert!(inbox_notice(&event, &agent, &spec()).is_none());
    }

    fn contributes() -> Contributes {
        Contributes::parse(Some(&json!({
            "pages": [{"id": "board", "route": "boards/:board?", "title": "Boards"}],
            "slots": [
                {"slot": "repo.tab", "id": "boards", "page": "board"},
                {"slot": "entity.panel:issue", "id": "issue-board", "render": "issue_panel"},
                {"slot": "file.renderer:*.md", "id": "md"},
                {"slot": "settings.repo", "id": "settings", "right": "admin"},
            ],
        })))
        .expect("valid")
    }

    fn context_for(id: &str, view: ViewContext) -> Result<SlotContext, CallReply> {
        let target = contributes().render_target(id).expect("a target");
        let held = Held::of(&["read", "write", "bogus"], "boards.example", [].iter());
        view_context(
            &spec(),
            Some(&target),
            &view,
            &Caller::user("acct_x"),
            &held,
        )
    }

    fn kind(reply: CallReply) -> String {
        match reply {
            CallReply::Failed { kind, .. } => kind.to_string(),
            CallReply::Ok(value) => format!("ok {value}"),
        }
    }

    #[test]
    fn a_page_gets_its_slot_contribution_and_route() {
        let view = ViewContext {
            route: Some("boards/triage".into()),
            git_ref: Some("main".into()),
            ..ViewContext::default()
        };
        let context = context_for("boards", view).expect("context");
        assert_eq!(context.slot.as_deref(), Some("repo.tab"));
        assert_eq!(context.contribution.as_deref(), Some("board"));
        assert_eq!(
            context.route,
            vec![("board".to_owned(), "triage".to_owned())]
        );
        assert_eq!(context.rights, ["read", "participate", "write"]);
        let extra: Value =
            serde_json::from_str(context.extra.as_deref().expect("extra")).expect("JSON");
        assert_eq!(extra["role"], "owner");
        assert_eq!(extra["repositoryPath"], "acme/web");
        assert_eq!(context.repo.as_deref(), Some("repo"));
        assert_eq!(context.git_ref, None, "repo.tab provides no ref");
        let missing = ViewContext {
            route: Some("elsewhere".into()),
            ..ViewContext::default()
        };
        assert_eq!(
            kind(context_for("board", missing).expect_err("no route")),
            "not_found"
        );
    }

    #[test]
    fn an_entity_panel_gets_its_entity_of_its_kind() {
        let issue = ViewContext {
            entity: Some(ViewEntity {
                kind: "issue".into(),
                id: "12".into(),
            }),
            path: Some("ignored".into()),
            ..ViewContext::default()
        };
        let context = context_for("issue-board", issue).expect("context");
        assert_eq!(context.slot.as_deref(), Some("entity.panel:issue"));
        assert_eq!(context.contribution.as_deref(), Some("issue-board"));
        let entity = context.entity.expect("entity");
        assert_eq!((entity.kind.as_str(), entity.id.as_str()), ("issue", "12"));
        assert_eq!(context.path, None);
        let change = ViewContext {
            entity: Some(ViewEntity {
                kind: "change".into(),
                id: "k".into(),
            }),
            ..ViewContext::default()
        };
        assert_eq!(
            kind(context_for("issue-board", change).expect_err("kind")),
            "invalid"
        );
        assert_eq!(
            kind(context_for("issue-board", ViewContext::default()).expect_err("none")),
            "invalid"
        );
    }

    #[test]
    fn a_file_renderer_gets_matching_files_only() {
        let file = |path: &str| ViewContext {
            git_ref: Some("main".into()),
            path: Some(path.into()),
            ..ViewContext::default()
        };
        let context = context_for("md", file("docs/guide.md")).expect("context");
        assert_eq!(context.git_ref.as_deref(), Some("main"));
        assert_eq!(context.path.as_deref(), Some("docs/guide.md"));
        assert_eq!(
            kind(context_for("md", file("src/main.rs")).expect_err("glob")),
            "not_found"
        );
    }

    #[test]
    fn rights_are_checked_per_contribution() {
        let held =
            |rights: &[&str]| Held::of(rights, "boards.example", ["manage".to_owned()].iter());
        let writer = held(&["read", "write"]);
        let target = contributes().render_target("settings").expect("settings");
        assert!(lacks(&writer, target.right, &[], "settings").is_some());
        assert!(lacks(&held(&["admin"]), target.right, &[], "settings").is_none());
        let manages = held(&["read", "boards.manage"]);
        assert!(lacks(&manages, target.right, &["manage".to_owned()], "settings").is_none());
        let tab = contributes().render_target("boards").expect("tab");
        assert!(lacks(&writer, tab.right, &[], "boards").is_none());
        assert!(lacks(&held(&[]), tab.right, &[], "boards").is_some());
    }

    #[test]
    fn emitted_event_types() {
        assert!(valid_event_kind("issue.created"));
        assert!(!valid_event_kind("Issue.created"));
        assert!(!valid_event_kind("issue..created"));
        assert!(!valid_event_kind(""));
    }

    #[test]
    fn issue_snapshots_carry_an_open_count() {
        let ext = "issues.tartan.rawkode.academy";
        let open = json!({"number": 3, "state": "open", "version": 2});
        let row = issue_count(ext, "issue.created", &open).expect("a snapshot");
        assert_eq!((row.child.as_str(), row.count, row.version), ("3", 1, 2));
        let closed = json!({"number": 3, "state": "closed", "version": 5});
        let row = issue_count(ext, &format!("x.{ext}.issue.updated"), &closed).expect("a snapshot");
        assert_eq!((row.count, row.version), (0, 5));
        assert!(issue_count(ext, "issue.commented", &open).is_none());
        assert!(
            issue_count(ext, "issue.created", &json!({"number": 1, "state": "open"})).is_none()
        );
    }

    #[test]
    fn openspec_summary_narrows_the_existing_call_and_preserves_failures() {
        let manifest = Manifest::parse(include_bytes!(
            "../../../../extensions/openspec/tartan.json"
        ))
        .expect("OpenSpec");
        let read = &manifest.read_contracts[0];
        let projection = Some(read);
        let privileged = vec!["read".into(), "write".into(), "builds.read".into()];
        let allowed = &manifest.raw["permissions"]["calls"];
        let check = |repo: &str, tool: &str| {
            check_outbound_call(
                &manifest.id,
                "repo-1",
                allowed,
                &privileged,
                &[],
                &read.extension,
                Some(repo),
                tool,
                r#"{"number":188}"#,
            )
        };
        assert!(check("repo-1", "get").is_ok());
        assert!(matches!(
            check("repo-1", "merge"),
            Err(ExtensionError::Denied(_))
        ));
        assert!(matches!(
            check("repo-2", "get"),
            Err(ExtensionError::Denied(_))
        ));
        assert_eq!(outbound_rights(&privileged, projection), ["read"]);
        assert_eq!(outbound_rights(&privileged, None), privileged);
        assert!(outbound_rights(&["builds.read".into()], projection).is_empty());

        let malformed = json!({"pull":{"private":"must not echo"}});
        assert!(matches!(
            outbound_reply(projection, CallReply::Ok(malformed.clone())),
            Err(ExtensionError::Internal(message)) if !message.contains("must not echo")
        ));
        assert_eq!(
            outbound_reply(None, CallReply::Ok(malformed.clone())).expect("legacy"),
            malformed.to_string()
        );
        assert!(matches!(
            outbound_reply(projection, refusal(CallErrorKind::Denied, "denied".into())),
            Err(ExtensionError::Denied(_))
        ));
        assert!(matches!(
            outbound_reply(
                projection,
                refusal(CallErrorKind::NotFound, "absent".into())
            ),
            Err(ExtensionError::NotFound(_))
        ));
    }

    #[test]
    fn outbound_call_guard_rejects_self_calls_depth_and_empty_rights() {
        let allowed = json!({
            "x.self": ["ping"],
            "x.other": ["get"]
        });
        let read = vec!["read".to_owned()];

        // Empty rights fail closed.
        let err = check_outbound_call(
            "x.self",
            "repo-1",
            &allowed,
            &[],
            &["inst-1".to_owned()],
            "x.other",
            Some("repo-1"),
            "get",
            "{}",
        )
        .expect_err("empty rights must fail closed");
        assert!(matches!(err, ExtensionError::Denied(_)), "{err:?}");

        // Self-call is refused immediately.
        let err = check_outbound_call(
            "x.self",
            "repo-1",
            &allowed,
            &read,
            &["inst-1".to_owned()],
            "x.self",
            Some("repo-1"),
            "ping",
            "{}",
        )
        .expect_err("self-call must be refused");
        assert!(
            matches!(err, ExtensionError::Denied(ref msg) if msg.contains("cyclic")),
            "{err:?}"
        );

        // Exceeding max call depth is refused.
        let deep_stack: Vec<String> = (0..MAX_CALL_DEPTH).map(|i| format!("inst-{i}")).collect();
        let err = check_outbound_call(
            "x.self",
            "repo-1",
            &allowed,
            &read,
            &deep_stack,
            "x.other",
            Some("repo-1"),
            "get",
            "{}",
        )
        .expect_err("max call depth must be refused");
        assert!(
            matches!(err, ExtensionError::Denied(ref msg) if msg.contains("depth")),
            "{err:?}"
        );

        // Normal cross-extension call passes pre-RPC check.
        let (repo, args) = check_outbound_call(
            "x.self",
            "repo-1",
            &allowed,
            &read,
            &["inst-1".to_owned()],
            "x.other",
            Some("repo-1"),
            "get",
            r#"{"id":1}"#,
        )
        .expect("allowed call");
        assert_eq!(repo, "repo-1");
        assert_eq!(args, json!({"id": 1}));
    }

    #[test]
    fn sql_rows_ignores_leading_comments_for_reads_only() {
        let rows = sql_rows("/* lead */ SELECT 1", vec!["x".into()], vec![], 5);
        assert_eq!(rows.rows_written, 0);
        let rows = sql_rows("INSERT INTO t VALUES (1)", vec![], vec![], 3);
        assert_eq!(rows.rows_written, 3);
    }

    #[test]
    fn target_cycle_detection_rejects_self_and_indirect_cycles() {
        // Direct self-call
        let err = check_target_cycle("inst-a", &["inst-a".into()], "x.a", "inst-a")
            .expect_err("self-call");
        assert!(matches!(err, ExtensionError::Denied(_)));

        // Indirect cycle: A -> B -> A
        let err = check_target_cycle(
            "inst-b",
            &["inst-a".into(), "inst-b".into()],
            "x.a",
            "inst-a",
        )
        .expect_err("indirect cycle");
        assert!(
            matches!(err, ExtensionError::Denied(ref msg) if msg.contains("cyclic")),
            "{err:?}"
        );

        // Acyclic chain: A -> B -> C
        assert!(
            check_target_cycle(
                "inst-b",
                &["inst-a".into(), "inst-b".into()],
                "x.c",
                "inst-c",
            )
            .is_ok()
        );
    }

    #[test]
    fn timer_validation_enforces_key_and_horizon_caps() {
        let now = 1_700_000_000_000_i64;
        assert!(validate_timer("", 1_700_000_001_000, now).is_err());
        assert!(
            validate_timer(&"k".repeat(MAX_TIMER_KEY_BYTES + 1), 1_700_000_001_000, now).is_err()
        );
        assert!(validate_timer("ok", u64::MAX, now).is_err());
        assert!(
            validate_timer(
                "too-far",
                u64::try_from(now + MAX_TIMER_HORIZON_MS + 1).expect("u64"),
                now
            )
            .is_err()
        );
        assert_eq!(
            validate_timer("ok", 1_700_000_060_000, now).expect("valid"),
            1_700_000_060_000
        );
    }
}
