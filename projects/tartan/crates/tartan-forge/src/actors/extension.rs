//! The extension actor: one per installation. Its SQLite database is the installation's own;
//! the host keeps its tables there under the `_tartan_` prefix, which the extension cannot reach.

use std::sync::Arc;

use anyhow::{Result, bail};
use async_trait::async_trait;
use rivetkit::prelude::*;
use rivetkit::{BindParam, ColumnValue, Handler, SqliteDb, TypedClientExt, action};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tartan_extensions::contributions::{
    ContextField, RenderTarget, Slot, check_input, match_route,
};
use tartan_extensions::{
    Actor as ExtensionActor, ActorKind, CallEnvironment, CallLimits, CallOutcome, Contributes,
    Effect, EntityRef, ExtensionError, InstallMode, Right, SlotContext, SqlBackend, SqlRows,
    SqlValue, ToolCaller, apply_migrations,
};
use tokio::sync::Mutex;

use crate::Envelope;
use crate::actors::{Destroy, apply_schema, key_id};
use crate::event_log::{EVENT_LOG_SCHEMA, ReadEvents, ReadRecentEvents, append, read, read_recent};
use crate::extensions::Loaded;
use crate::outbox::{Flush, Outbox, SubscriberSource};
use crate::rollup::{self, ChildCount, PushOpenIssues, ROLLUP_SCHEMA};
use crate::services::services;
use crate::sql::{param_text, text};

/// The extension actor.
pub struct Extension {
    id: String,
    outbox: Arc<Outbox>,
    // One call at a time: an extension's statements are not wrapped in a transaction, so calls
    // must not interleave.
    calls: Mutex<()>,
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
        project TEXT
    );
    CREATE TABLE IF NOT EXISTS _tartan_cursors (
        source TEXT PRIMARY KEY,
        seq INTEGER NOT NULL
    );
    CREATE TABLE IF NOT EXISTS _tartan_dead_letters (
        source TEXT NOT NULL,
        seq INTEGER NOT NULL,
        type TEXT NOT NULL,
        reason TEXT NOT NULL,
        at_ms INTEGER NOT NULL,
        PRIMARY KEY (source, seq)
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
        kind: String,
        /// The extension's message.
        message: String,
    },
}

/// Applies an installation's spec: installs it (migrations, then `init`), upgrades it to a new
/// package (the new migrations, then `init` again) or changes its configuration, and enables it
/// if it was disabled. Repeating it changes nothing.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Init {
    /// What to install.
    pub spec: InstallationSpec,
}

impl Action for Init {
    type Output = ();

    const NAME: &'static str = "init";
}

/// Disables the installation: its configuration removed it. Its data is kept, so configuring it
/// again restores it; until then every call is refused.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Disable {}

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
        }
    }

    /// An access token acting for `did`.
    pub fn agent(token_id: &str, did: impl Into<String>) -> Self {
        Self {
            kind: CallerKind::Agent,
            id: format!("token:{token_id}"),
            on_behalf_of: Some(did.into()),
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
    /// The principal's rights (`read`, `participate`, `write`, `admin`). The call is refused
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

/// Events for the installation's `on-event`, in order, from one source. Each event reaches
/// `on-event` once; one the extension fails is kept as a dead letter and the rest continue.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DeliverEvents {
    /// The source.
    pub source: String,
    /// The events, in order.
    pub events: Vec<Envelope>,
}

impl Action for DeliverEvents {
    type Output = ();

    const NAME: &'static str = "deliverEvents";
}

/// A timer the extension set came due. Scheduled by the actor itself.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Timer {
    /// The timer's key.
    pub key: String,
}

impl Action for Timer {
    type Output = ();

    const NAME: &'static str = "timer";
}

#[async_trait]
impl Actor for Extension {
    type Input = ();
    type Actions = (
        Init,
        Disable,
        CallTool,
        Render,
        Act,
        Badges,
        DeliverEvents,
        Timer,
        ReadEvents,
        ReadRecentEvents,
        Flush,
        PushOpenIssues,
        Destroy,
    );
    type Events = ();
    type ConnParams = ();
    type Action = action::Raw;

    async fn create(ctx: &Ctx<Self>) -> Result<Self> {
        apply_schema(ctx.sql(), EVENT_LOG_SCHEMA).await?;
        crate::actors::add_column(ctx.sql(), "_tartan_installation", "project", "TEXT").await?;
        apply_schema(ctx.sql(), SCHEMA).await?;
        apply_schema(ctx.sql(), ROLLUP_SCHEMA).await?;
        let id = key_id(ctx.key())?;
        let outbox = Outbox::new(format!("extension:{id}"));
        let repo = ctx
            .sql()
            .query("SELECT repo_id, project FROM _tartan_installation", None)
            .await?;
        if let Some(row) = repo.rows.first() {
            outbox.set_repo(text(row, 0)?);
            outbox.set_project(
                project_of(crate::sql::optional_text(row, 1)?)?
                    .map_or_else(String::new, |project| project.name),
            );
        }
        Ok(Self {
            outbox,
            id,
            calls: Mutex::new(()),
        })
    }

    async fn on_start(self: Arc<Self>, ctx: Ctx<Self>) -> Result<()> {
        self.outbox.flush_later(&ctx, SubscriberSource::Forge);
        push_open_issues_later(&ctx, &self.id);
        Ok(())
    }
}

impl Extension {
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

    /// The environment of a call acting for `viewer`.
    fn environment(
        &self,
        ctx: &Ctx<Self>,
        spec: &InstallationSpec,
        loaded: &Loaded,
        viewer: &Caller,
    ) -> CallEnvironment {
        let caller = self.caller(ctx, spec, loaded, viewer, full_rights());
        CallEnvironment {
            sql: Arc::new(ActorSql(ctx.sql().clone())),
            config: spec.config.clone(),
            limits: CallLimits::default(),
            label: format!("{}@{}", spec.extension_id, self.id),
            caller,
        }
    }

    /// The installation's `calls` import acting for `viewer` with `rights`: every tool it calls
    /// must declare access within them, and with only `read` runs read-only.
    fn caller(
        &self,
        ctx: &Ctx<Self>,
        spec: &InstallationSpec,
        loaded: &Loaded,
        viewer: &Caller,
        rights: Vec<String>,
    ) -> Option<Arc<dyn ToolCaller>> {
        ctx.client().ok().map(|client| {
            Arc::new(InstallationCaller {
                client,
                repo_id: spec.repo_id.clone(),
                project: spec
                    .project
                    .as_ref()
                    .map_or_else(String::new, |p| p.name.clone()),
                allowed: loaded.package.manifest.raw["permissions"]["calls"].clone(),
                viewer: viewer.clone(),
                rights,
            }) as Arc<dyn ToolCaller>
        })
    }

    /// The principal an installation acts as when no person does: for events and timers.
    fn own_principal(&self) -> Caller {
        Caller {
            kind: CallerKind::Ext,
            id: format!("extension:{}", self.id),
            on_behalf_of: None,
        }
    }

    /// Applies a successful call's effects and turns its result into a reply.
    async fn reply(
        &self,
        ctx: &Ctx<Self>,
        spec: &InstallationSpec,
        viewer: &Caller,
        outcome: CallOutcome<String>,
    ) -> Result<CallReply> {
        self.apply_effects(ctx, spec, Some(viewer), outcome.effects)
            .await?;
        Ok(match outcome.result {
            Ok(json) => match serde_json::from_str(&json) {
                Ok(value) => CallReply::Ok(value),
                Err(_) => CallReply::Failed {
                    kind: "internal".to_owned(),
                    message: "the extension returned a result that is not JSON".to_owned(),
                },
            },
            Err(error) => failed(error),
        })
    }

    async fn apply_effects(
        &self,
        ctx: &Ctx<Self>,
        spec: &InstallationSpec,
        viewer: Option<&Caller>,
        effects: Vec<Effect>,
    ) -> Result<()> {
        let mut emitted = Vec::new();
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
                    if let Some(viewer) = viewer
                        && let Some(notice) = inbox_notice(&envelope, viewer, spec)
                    {
                        envelope["notice"] = notice;
                    }
                    emitted.push((format!("x.{}.{kind}", spec.extension_id), envelope));
                }
                Effect::SetTimer { key, at_ms } => {
                    let args = rivetkit::action::encode_positional(&Timer { key })?;
                    ctx.schedule()
                        .at(i64::try_from(at_ms)?, Timer::NAME, &args)
                        .await?;
                }
            }
        }
        if emitted.is_empty() {
            return Ok(());
        }
        let source = self.outbox_source();
        // Issue snapshots update the open-issue count with the events that carry them. Before
        // the first count the whole log is counted instead, these events included.
        let counted = rollup::counted(ctx.sql()).await?;
        let snapshots: Vec<ChildCount> = emitted
            .iter()
            .filter_map(|(kind, data)| issue_count(&spec.extension_id, kind, &data["data"]))
            .collect();
        let count_now = !counted || !snapshots.is_empty();
        let changed = ctx
            .sql()
            .transaction(
                move |tx| async move {
                    for (kind, data) in emitted {
                        append(&tx, &source, &kind, data).await?;
                    }
                    if counted && !snapshots.is_empty() {
                        return rollup::record_in(&tx, &snapshots).await;
                    }
                    Ok(false)
                },
                SqliteTransactionOptions {
                    name: Some("emit"),
                    timeout: None,
                },
            )
            .await?;
        self.outbox.flush_later(ctx, SubscriberSource::Forge);
        if changed || (count_now && !counted) {
            push_open_issues_later(ctx, &self.id);
        }
        Ok(())
    }

    fn outbox_source(&self) -> String {
        format!("extension:{}", self.id)
    }
}

impl Handler<Init> for Extension {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: Init) -> Result<()> {
        let spec = action.spec;
        if spec.installation_id != self.id {
            bail!(
                "init for installation {} sent to {}",
                spec.installation_id,
                self.id
            );
        }
        let _call = self.calls.lock().await;
        let current = self.spec(&ctx).await?;
        let disabled = self.disabled(&ctx).await?;
        if current.as_ref() == Some(&spec) && !disabled {
            return Ok(());
        }
        let loaded = services()?
            .extensions
            .load(&spec.extension_id, &spec.version, &spec.digest)
            .await?;
        self.outbox.set_repo(spec.repo_id.clone());
        self.outbox.set_project(
            spec.project
                .as_ref()
                .map_or_else(String::new, |project| project.name.clone()),
        );
        // A new package (or none yet) runs its migrations and `init`; a configuration change
        // alone does not.
        if current.as_ref().map(|c| c.digest.as_str()) != Some(spec.digest.as_str()) {
            let sql = ActorSql(ctx.sql().clone());
            apply_migrations(&sql, &loaded.package.migrations).await?;
            let principal = self.own_principal();
            let outcome = loaded
                .component
                .init(self.environment(&ctx, &spec, &loaded, &principal))
                .await?;
            if let Err(error) = outcome.result {
                let CallReply::Failed { kind, message } = failed(error) else {
                    unreachable!("failed() returns Failed");
                };
                bail!("{} init failed ({kind}): {message}", spec.extension_id);
            }
            self.apply_effects(&ctx, &spec, None, outcome.effects)
                .await?;
        }
        ctx.sql()
            .execute(
                "INSERT OR REPLACE INTO _tartan_installation
                 (id, extension_id, version, digest, config, org_id, repo_id, path, disabled,
                  project)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, 0, ?)",
                Some(vec![
                    param_text(spec.installation_id.as_str()),
                    param_text(spec.extension_id.as_str()),
                    param_text(spec.version.as_str()),
                    param_text(spec.digest.as_str()),
                    param_text(spec.config.as_str()),
                    param_text(spec.parent_id.as_str()),
                    param_text(spec.repo_id.as_str()),
                    param_text(spec.path.as_str()),
                    crate::sql::param_optional_text(
                        spec.project
                            .as_ref()
                            .map(serde_json::to_string)
                            .transpose()?,
                    ),
                ]),
            )
            .await?;
        // An enabled installation's issues count again, and its repository may only now know it.
        rollup::set_active(ctx.sql(), true).await?;
        push_open_issues_later(&ctx, &self.id);
        Ok(())
    }
}

impl Handler<Disable> for Extension {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, _action: Disable) -> Result<()> {
        let _call = self.calls.lock().await;
        ctx.sql()
            .execute("UPDATE _tartan_installation SET disabled = 1", None)
            .await?;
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
    }
}

impl Handler<Destroy> for Extension {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, _action: Destroy) -> Result<()> {
        // Waits for a call in progress, so none is cut short.
        let _call = self.calls.lock().await;
        ctx.destroy()
    }
}

impl Handler<PushOpenIssues> for Extension {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, _action: PushOpenIssues) -> Result<()> {
        push_open_issues_later(&ctx, &self.id);
        Ok(())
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
        kind: "internal".to_owned(),
        message: format!("the extension returned invalid tartan-ui: {message}"),
    }
}

fn refusal(kind: &str, message: String) -> CallReply {
    CallReply::Failed {
        kind: kind.to_owned(),
        message,
    }
}

/// `denied` unless `rights` hold `needed`.
fn lacks(rights: &[String], needed: Right, what: &str) -> Option<CallReply> {
    if Right::set(rights).contains(&needed) {
        return None;
    }
    Some(refusal(
        "denied",
        format!("{what} needs the {} right", needed.as_str()),
    ))
}

impl Handler<CallTool> for Extension {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: CallTool) -> Result<CallReply> {
        let _call = self.calls.lock().await;
        let (spec, loaded) = self.installed(&ctx).await?;
        if let Some(pin) = &action.pin
            && *pin != format!("{}.{}", spec.installation_id, spec.digest)
        {
            return Ok(CallReply::Failed {
                kind: "conflict".to_owned(),
                message: "installation changed; list tools again".to_owned(),
            });
        }
        let mut context = slot_context(&spec, &action.viewer);
        let declared = declared_tool_access(&loaded.package.manifest.raw, &action.tool);
        // Keep the token's actual rights intact for nested calls. Augment only the
        // pinned outer tool after checking the immutable manifest under this lock.
        let mut local = action.rights.clone();
        if action.granted {
            if action.pin.is_none()
                || action.viewer.kind != CallerKind::Agent
                || action.rights != ["read"]
                || declared == Right::Read
            {
                return Ok(refusal("denied", "invalid tool grant".into()));
            }
            local.push(declared.as_str().into());
        }
        grant(&mut context, &local);
        let level = Right::level(&local);
        if declared > level {
            let message = match level {
                Right::Participate => format!(
                    "{} {} is declared access {}: participants may call only participate \
                     tools; only forge owners can make other changes",
                    spec.extension_id,
                    action.tool,
                    declared.as_str()
                ),
                _ => format!(
                    "read-only: {} {} changes data; only forge owners can make changes \
                     until membership exists",
                    spec.extension_id, action.tool
                ),
            };
            return Ok(CallReply::Failed {
                kind: "denied".to_owned(),
                message,
            });
        }
        let mut env = self.environment(&ctx, &spec, &loaded, &action.viewer);
        env.caller = self.caller(&ctx, &spec, &loaded, &action.viewer, action.rights.clone());
        let outcome = if level == Right::Read {
            loaded
                .component
                .call_read_tool(env, &action.tool, &action.args.to_string(), &context)
                .await?
        } else {
            loaded
                .component
                .call_tool(env, &action.tool, &action.args.to_string(), &context)
                .await?
        };
        self.reply(&ctx, &spec, &action.viewer, outcome).await
    }
}

impl Handler<Render> for Extension {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: Render) -> Result<CallReply> {
        let _call = self.calls.lock().await;
        let (spec, loaded) = self.installed(&ctx).await?;
        let contributes = &loaded.package.manifest.contributes;
        let Some(target) = contributes.render_target(&action.contribution) else {
            return Ok(refusal(
                "not_found",
                format!(
                    "{} contributes no page or slot {:?}",
                    spec.extension_id, action.contribution
                ),
            ));
        };
        if let Some(denied) = lacks(&action.rights, target.right, &target.contribution) {
            return Ok(denied);
        }
        let context = match view_context(
            &spec,
            Some(&target),
            &action.context,
            &action.viewer,
            &action.rights,
        ) {
            Ok(context) => context,
            Err(reply) => return Ok(reply),
        };
        let mut env = self.environment(&ctx, &spec, &loaded, &action.viewer);
        env.caller = self.caller(&ctx, &spec, &loaded, &action.viewer, read_rights());
        let outcome = loaded
            .component
            .render(env, &target.renderer, &context, &action.props.to_string())
            .await?;
        let reply = self.reply(&ctx, &spec, &action.viewer, outcome).await?;
        Ok(checked_document(reply, contributes))
    }
}

impl Handler<Act> for Extension {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: Act) -> Result<CallReply> {
        let _call = self.calls.lock().await;
        let (spec, loaded) = self.installed(&ctx).await?;
        let contributes = &loaded.package.manifest.contributes;
        let Some(declared) = contributes.action(&action.action) else {
            return Ok(refusal(
                "not_found",
                format!(
                    "{} declares no action {:?}",
                    spec.extension_id, action.action
                ),
            ));
        };
        if let Some(denied) = lacks(
            &action.rights,
            declared.right,
            &format!("action {}", declared.id),
        ) {
            return Ok(denied);
        }
        if let Some(schema) = &declared.input
            && let Err(problem) = check_input(schema, &action.payload)
        {
            return Ok(refusal("invalid", problem));
        }
        let target = match &action.contribution {
            Some(id) => match contributes.render_target(id) {
                Some(target) => Some(target),
                None => {
                    return Ok(refusal(
                        "not_found",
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
            &action.rights,
        ) {
            Ok(context) => context,
            Err(reply) => return Ok(reply),
        };
        let mut env = self.environment(&ctx, &spec, &loaded, &action.viewer);
        env.caller = self.caller(&ctx, &spec, &loaded, &action.viewer, action.rights.clone());
        let outcome = loaded
            .component
            .on_action(env, &action.action, &action.payload.to_string(), &context)
            .await?;
        let reply = self.reply(&ctx, &spec, &action.viewer, outcome).await?;
        Ok(checked_action_result(reply, contributes))
    }
}

impl Handler<Badges> for Extension {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: Badges) -> Result<CallReply> {
        let _call = self.calls.lock().await;
        let (spec, loaded) = self.installed(&ctx).await?;
        let contributes = &loaded.package.manifest.contributes;
        if !contributes.has_badges() {
            return Ok(CallReply::Ok(json!({})));
        }
        let context = match view_context(
            &spec,
            None,
            &ViewContext::default(),
            &action.viewer,
            &action.rights,
        ) {
            Ok(context) => context,
            Err(reply) => return Ok(reply),
        };
        let mut env = self.environment(&ctx, &spec, &loaded, &action.viewer);
        env.caller = self.caller(&ctx, &spec, &loaded, &action.viewer, read_rights());
        let outcome = loaded.component.badges(env, &context).await?;
        Ok(
            match self.reply(&ctx, &spec, &action.viewer, outcome).await? {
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
                CallReply::Ok(_) => refusal("internal", "badges returns an object".to_owned()),
                failed => failed,
            },
        )
    }
}

impl Handler<DeliverEvents> for Extension {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: DeliverEvents) -> Result<()> {
        // An installation never receives its own events, so an extension that emits what it
        // subscribes to cannot feed itself.
        if action.source == self.outbox_source() {
            return Ok(());
        }
        let _call = self.calls.lock().await;
        let (spec, loaded) = self.installed(&ctx).await?;
        let mut cursor = event_cursor(&ctx, &action.source).await?;
        for envelope in action.events {
            if envelope.seq <= cursor {
                continue;
            }
            let event = to_extension_event(&envelope, &spec);
            let failure = match loaded
                .component
                .on_event(
                    self.environment(&ctx, &spec, &loaded, &self.own_principal()),
                    &event,
                )
                .await
            {
                Ok(outcome) => match outcome.result {
                    Ok(()) => {
                        self.apply_effects(&ctx, &spec, None, outcome.effects)
                            .await?;
                        None
                    }
                    Err(error) => match failed(error) {
                        CallReply::Failed { kind, message } => Some(format!("{kind}: {message}")),
                        CallReply::Ok(_) => None,
                    },
                },
                // A trap, an exhausted limit or a timeout: the same event would fail again.
                Err(error) => Some(format!("{error:#}")),
            };
            if let Some(reason) = failure {
                tracing::warn!(installation = %self.id, source = %envelope.source,
                    seq = envelope.seq, %reason, "on-event failed; kept as a dead letter");
                ctx.sql()
                    .execute(
                        "INSERT OR REPLACE INTO _tartan_dead_letters
                         (source, seq, type, reason, at_ms) VALUES (?, ?, ?, ?, ?)",
                        Some(vec![
                            param_text(envelope.source.as_str()),
                            BindParam::Integer(i64::try_from(envelope.seq)?),
                            param_text(envelope.kind.as_str()),
                            param_text(reason),
                            BindParam::Integer(crate::sql::now_ms()),
                        ]),
                    )
                    .await?;
            }
            cursor = envelope.seq;
            ctx.sql()
                .execute(
                    "INSERT INTO _tartan_cursors (source, seq) VALUES (?, ?)
                     ON CONFLICT (source) DO UPDATE SET seq = MAX(seq, excluded.seq)",
                    Some(vec![
                        param_text(action.source.as_str()),
                        BindParam::Integer(i64::try_from(cursor)?),
                    ]),
                )
                .await?;
        }
        Ok(())
    }
}

impl Handler<Timer> for Extension {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: Timer) -> Result<()> {
        let _call = self.calls.lock().await;
        let (spec, loaded) = self.installed(&ctx).await?;
        let outcome = loaded
            .component
            .on_timer(
                self.environment(&ctx, &spec, &loaded, &self.own_principal()),
                &action.key,
            )
            .await?;
        if let Err(error) = &outcome.result {
            tracing::warn!(installation = %self.id, key = %action.key, ?error, "on-timer failed");
        }
        self.apply_effects(&ctx, &spec, None, outcome.effects).await
    }
}

impl Handler<ReadEvents> for Extension {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: ReadEvents) -> Result<Vec<Envelope>> {
        read(ctx.sql(), &self.outbox_source(), action.after, action.limit).await
    }
}

impl Handler<ReadRecentEvents> for Extension {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        action: ReadRecentEvents,
    ) -> Result<Vec<Envelope>> {
        read_recent(
            ctx.sql(),
            &self.outbox_source(),
            action.before,
            action.limit,
        )
        .await
    }
}

impl Handler<Flush> for Extension {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, _action: Flush) -> Result<()> {
        self.outbox.flush(&ctx, SubscriberSource::Forge).await
    }
}

/// The last sequence number of `source` the installation has processed.
async fn event_cursor(ctx: &Ctx<Extension>, source: &str) -> Result<u64> {
    let result = ctx
        .sql()
        .query(
            "SELECT seq FROM _tartan_cursors WHERE source = ?",
            Some(vec![param_text(source)]),
        )
        .await?;
    match result.rows.first() {
        Some(row) => Ok(u64::try_from(crate::sql::integer(row, 0)?)?),
        None => Ok(0),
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
        extra: Some(
            serde_json::json!({
                "repositoryPath": spec.path,
                "project": spec.project,
            })
            .to_string(),
        ),
    }
}

/// Gives `context` the caller's rights and, in `extra`, their role (design D4): `owner` for
/// those who may write (only owners do), `participant`, or `reader`.
fn grant(context: &mut SlotContext, rights: &[String]) {
    context.rights = Right::set(rights)
        .into_iter()
        .map(|r| r.as_str().to_owned())
        .collect();
    let role = match Right::level(rights) {
        Right::Write | Right::Admin => "owner",
        Right::Participate => "participant",
        Right::Read => "reader",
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
    rights: &[String],
) -> Result<SlotContext, CallReply> {
    let mut context = slot_context(spec, viewer);
    grant(&mut context, rights);
    let Some(target) = target else {
        return Ok(context);
    };
    let slot = Slot::parse(&target.slot).map_err(|e| refusal("internal", e))?;
    context.slot = Some(target.slot.clone());
    context.contribution = Some(target.contribution.clone());
    if slot.provides(ContextField::Route) {
        let pattern = target.route.as_deref().unwrap_or_default();
        let path = view.route.as_deref().unwrap_or_default().trim_matches('/');
        context.route = match_route(pattern, path).ok_or_else(|| {
            refusal(
                "not_found",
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
                    "invalid",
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
                "not_found",
                format!("{} does not render {path:?}", target.contribution),
            ));
        }
        context.path = Some(path);
    }
    if slot.provides(ContextField::Entity) {
        let entity = view.entity.clone().ok_or_else(|| {
            refusal(
                "invalid",
                format!("slot {} needs the view's entity", slot.spec.name),
            )
        })?;
        let kind = match slot.spec.name {
            "change.panel" => Some("change"),
            _ => slot.parameter.as_deref(),
        };
        if kind.is_some_and(|kind| kind != entity.kind) {
            return Err(refusal(
                "invalid",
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
    let (kind, message) = match error {
        ExtensionError::Denied(m) => ("denied", m),
        ExtensionError::NotFound(m) => ("not_found", m),
        ExtensionError::Invalid(m) => ("invalid", m),
        ExtensionError::Conflict(m) => ("conflict", m),
        ExtensionError::Unavailable(m) => ("unavailable", m),
        ExtensionError::Internal(m) => ("internal", m),
    };
    CallReply::Failed {
        kind: kind.to_owned(),
        message,
    }
}

/// The access `manifest` declares for `tool` (`contributes.tools`): `read`, `participate` or
/// `write`, which a tool it does not declare, or one with no or an unknown `access`, has.
fn declared_tool_access(manifest: &Value, tool: &str) -> Right {
    manifest["contributes"]["tools"]
        .as_array()
        .and_then(|tools| tools.iter().find(|t| t["name"] == tool))
        .map_or(Right::Write, Right::tool_access)
}

/// The rights of a call no person makes (events, timers, setup): every one.
fn full_rights() -> Vec<String> {
    ["read", "participate", "write", "admin"]
        .map(str::to_owned)
        .to_vec()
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

/// Serves an installation's `calls` import: checks its manifest's `permissions.calls` and that
/// the target is on the caller's own repository, then calls the target installation's tool as
/// the same principal.
struct InstallationCaller {
    client: rivetkit::client::Client,
    /// The caller's repository, the only one it may call into.
    repo_id: String,
    /// The caller's project (`""`: the repository's own installations), whose installations
    /// its calls reach.
    project: String,
    /// `permissions.calls`: extension id to the tools it may call.
    allowed: Value,
    viewer: Caller,
    /// The rights of the call it serves, which every nested call is checked against.
    rights: Vec<String>,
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
        use rivetkit::TypedClientExt;
        use rivetkit::client::GetOptions;

        let permitted = self.allowed[extension]
            .as_array()
            .is_some_and(|tools| tools.iter().any(|t| t == tool));
        if !permitted {
            return Ok(Err(ExtensionError::Denied(format!(
                "permissions.calls does not allow {extension} {tool}"
            ))));
        }
        let Some(repo_id) = repo else {
            return Ok(Err(ExtensionError::Invalid(
                "repo is required: the caller's repository id".to_owned(),
            )));
        };
        if repo_id != self.repo_id {
            return Ok(Err(ExtensionError::Denied(
                "an installation may only call into its own repository".to_owned(),
            )));
        }
        let Ok(args) = serde_json::from_str::<Value>(args) else {
            return Ok(Err(ExtensionError::Invalid("args is not JSON".to_owned())));
        };
        let target = self.client.get_typed::<crate::Repo>(
            crate::actors::REPO,
            [repo_id],
            GetOptions::default(),
        )?;
        let installation = target
            .send(crate::InstallationQuery {
                extension_id: extension.to_owned(),
                project: self.project.clone(),
            })
            .await?;
        let Some(installation) = installation else {
            return Ok(Err(ExtensionError::NotFound(format!(
                "{extension} on repository {repo_id}"
            ))));
        };
        let reply = self
            .client
            .get_typed::<Extension>(
                crate::actors::EXTENSION,
                [installation.installation_id.as_str()],
                GetOptions::default(),
            )?
            .send(CallTool {
                pin: None,
                granted: false,
                tool: tool.to_owned(),
                args,
                viewer: self.viewer.clone(),
                rights: self.rights.clone(),
            })
            .await?;
        Ok(match reply {
            CallReply::Ok(value) => Ok(value.to_string()),
            CallReply::Failed { kind, message } => Err(match kind.as_str() {
                "denied" => ExtensionError::Denied(message),
                "not_found" => ExtensionError::NotFound(message),
                "invalid" => ExtensionError::Invalid(message),
                "conflict" => ExtensionError::Conflict(message),
                "unavailable" => ExtensionError::Unavailable(message),
                _ => ExtensionError::Internal(message),
            }),
        })
    }
}

/// The installation's database, as the extension host sees it.
struct ActorSql(SqliteDb);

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
    let leading = query
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let reads_only = matches!(leading.as_str(), "select" | "with");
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
        let result = self.0.execute(query, Some(bind_params(params))).await?;
        Ok(sql_rows(query, result.columns, result.rows, result.changes))
    }

    async fn exec_read_only(&self, query: &str, params: Vec<SqlValue>) -> Result<SqlRows> {
        // The transaction keeps the actor's other statements off the connection while
        // `query_only` is on, and its rollback undoes anything that slipped through.
        let transaction = self.0.begin_transaction(None).await?;
        let outcome = match transaction.exec("PRAGMA query_only = ON").await {
            Ok(_) => {
                let result = transaction.execute(query, Some(bind_params(params))).await;
                let reset = transaction.exec("PRAGMA query_only = OFF").await;
                result.and_then(|result| reset.map(|_| result))
            }
            Err(error) => Err(error),
        };
        transaction.rollback().await?;
        let result = outcome?;
        Ok(sql_rows(query, result.columns, result.rows, result.changes))
    }

    async fn exec_script(&self, script: &str) -> Result<()> {
        self.0.exec(script).await?;
        Ok(())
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
        let rights = vec!["read".to_owned(), "write".to_owned(), "bogus".to_owned()];
        view_context(
            &spec(),
            Some(&target),
            &view,
            &Caller::user("acct_x"),
            &rights,
        )
    }

    fn kind(reply: CallReply) -> String {
        match reply {
            CallReply::Failed { kind, .. } => kind,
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
        assert_eq!(context.rights, vec!["read".to_owned(), "write".to_owned()]);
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
        let rights = vec!["read".to_owned(), "write".to_owned()];
        let target = contributes().render_target("settings").expect("settings");
        assert!(lacks(&rights, target.right, "settings").is_some());
        assert!(lacks(&["admin".to_owned()], target.right, "settings").is_none());
        let tab = contributes().render_target("boards").expect("tab");
        assert!(lacks(&rights, tab.right, "boards").is_none());
        assert!(lacks(&[], tab.right, "boards").is_some());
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
}
