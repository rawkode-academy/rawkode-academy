//! The forge actor: one per forge. It records the root group, and owns the placement directory
//! and the subscriber registry. On start it migrates an org-based forge to the tree (design D5).

use std::collections::BTreeSet;
use std::sync::Arc;

use anyhow::{Result, bail};
use async_trait::async_trait;
use rivetkit::prelude::*;
use rivetkit::{Handler, action};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::actors::group::{Adopt, AdoptChild, InitGroup, group_source};
use crate::actors::subscriber::{Received, RenameSource};
use crate::actors::{CallerSpan, trace_actor_rpc};
use crate::actors::{apply_schema, table_exists};
use crate::event_log::{EVENT_LOG_SCHEMA, ReadEvents, append, read};
use crate::outbox::{Flush, FlushTree, Outbox, SubscriberSource};
use crate::sql::{integer, optional_text, param_integer, param_optional_text, param_text, text};
use crate::{Envelope, EventPattern, NodePath, Slug, group_handle, subscriber_handle};

/// The forge actor.
#[derive(Debug)]
pub struct Forge {
    outbox: Arc<Outbox>,
}

/// The source name of the forge's events.
const SOURCE: &str = "forge";

// An org-based forge also has an `orgs (slug, id, pool, ready)` table until it is migrated.
const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS root (
        id INTEGER PRIMARY KEY CHECK (id = 1),
        group_id TEXT NOT NULL,
        ready INTEGER NOT NULL DEFAULT 0
    );
    CREATE TABLE IF NOT EXISTS placements (
        target TEXT PRIMARY KEY,
        pool TEXT NOT NULL
    );
    CREATE TABLE IF NOT EXISTS subscribers (
        name TEXT PRIMARY KEY,
        pattern TEXT NOT NULL
    );
    CREATE TABLE IF NOT EXISTS installation_subscriptions (
        installation_id TEXT NOT NULL,
        pattern TEXT NOT NULL,
        repo_id TEXT NOT NULL,
        pool TEXT,
        project TEXT NOT NULL DEFAULT '',
        PRIMARY KEY (installation_id, pattern)
    );
    CREATE INDEX IF NOT EXISTS idx_installation_subscriptions_repo
        ON installation_subscriptions (repo_id, installation_id, pattern);
    CREATE INDEX IF NOT EXISTS idx_installation_subscriptions_repo_project
        ON installation_subscriptions (repo_id, project, installation_id, pattern);
    CREATE TABLE IF NOT EXISTS packages (
        id TEXT NOT NULL,
        version TEXT NOT NULL,
        digest TEXT NOT NULL,
        manifest TEXT NOT NULL,
        PRIMARY KEY (id, version)
    );
";

/// The root group: the top level of the forge's tree.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RootGroupInfo {
    /// The root group actor's id. The root always runs in the default pool.
    pub id: String,
}

/// A subscriber: who receives events, and which.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubscriberSpec {
    /// The subscriber actor's key.
    pub name: Slug,
    /// The event types it receives.
    pub pattern: EventPattern,
}

/// Who an outbox delivers to.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Recipient {
    /// A subscriber actor, which stores what it receives.
    Store {
        /// The subscriber.
        subscriber: SubscriberSpec,
    },
    /// An extension installation, which receives matching events through `on-event` from its
    /// repository and from the other extensions installed on that repository.
    Installation {
        /// The installation.
        installation_id: String,
        /// The event types it receives, in one delivery: it reads each source in order and
        /// remembers one place in it.
        patterns: Vec<EventPattern>,
        /// The repository it is installed on.
        repo_id: String,
        /// The pool its actor was created in.
        pool: Option<String>,
        /// The project it is installed on, `""` for the repository: it receives the events of
        /// its repository and of the installations on the same project.
        #[serde(default)]
        project: String,
    },
    /// The forge's inbox, which receives every event and files notifications from them.
    Inbox,
}

impl Recipient {
    /// The key the outbox keeps this recipient's cursor under.
    pub(crate) fn delivery_key(&self) -> String {
        match self {
            Self::Store { subscriber } => subscriber.name.to_string(),
            Self::Installation {
                installation_id, ..
            } => format!("installation:{installation_id}"),
            // Subscriber names are slugs, which cannot start with `_`.
            Self::Inbox => "_inbox".to_owned(),
        }
    }
}

/// Every recipient: the inbox, subscribers and extension installations.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ListRecipients {}

impl Action for ListRecipients {
    type Output = Vec<Recipient>;

    const NAME: &'static str = "listRecipients";
}

/// Default and maximum page sizes for [`ListScopedRecipients`].
pub(crate) const RECIPIENTS_PAGE_DEFAULT: u32 = 200;
const RECIPIENTS_PAGE_MAX: u32 = 500;

/// Pagination cursor for [`ListScopedRecipients`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "stage", rename_all = "snake_case")]
pub enum RecipientCursor {
    /// Continue scanning `subscribers` strictly after `after_name`.
    Subscribers {
        /// Last subscriber slug returned on the previous page.
        after_name: String,
    },
    /// Continue scanning `installation_subscriptions` strictly after `after_installation_id`.
    Installations {
        /// Last installation id returned on the previous page.
        after_installation_id: String,
    },
}

/// One page of recipients scoped to a specific event source.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScopedRecipientsPage {
    /// Recipients matching the requested scope in deterministic order.
    pub recipients: Vec<Recipient>,
    /// Cursor to fetch the next page, or `None` when complete.
    pub next_cursor: Option<RecipientCursor>,
}

/// Lists recipients eligible to receive events from `source`, filtered in SQL by `repo_id` and
/// `project` and paginated so large forges never perform forge-wide scans on every outbox flush.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ListScopedRecipients {
    /// The event source name (e.g. `"repo:<id>"`, `"extension:<id>"`, `"forge"`).
    pub source: String,
    /// The repository `source` belongs to, if any. When `None`, installation subscriptions are
    /// not queried.
    #[serde(default)]
    pub repo_id: Option<String>,
    /// The project of an extension source (`""` for repository-level); ignored unless `source`
    /// has the `"extension:"` prefix.
    #[serde(default)]
    pub project: String,
    /// Pagination cursor from a prior [`ScopedRecipientsPage`].
    #[serde(default)]
    pub cursor: Option<RecipientCursor>,
    /// Maximum recipients to return in this page (default 200, capped at 500).
    #[serde(default)]
    pub limit: u32,
}

impl Action for ListScopedRecipients {
    type Output = ScopedRecipientsPage;

    const NAME: &'static str = "listScopedRecipients";
}

/// Sets the event patterns an installation receives, replacing earlier ones.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SubscribeInstallation {
    /// The installation.
    pub installation_id: String,
    /// The event types it receives.
    pub patterns: Vec<EventPattern>,
    /// The repository it is installed on, whose events and extensions' events it receives.
    pub repo_id: String,
    /// The pool its actor was created in.
    pub pool: Option<String>,
    /// The project it is installed on, `""` for the repository.
    #[serde(default)]
    pub project: String,
}

impl Action for SubscribeInstallation {
    type Output = ();

    const NAME: &'static str = "subscribeInstallation";
}

/// The root group, created on first use.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct RootGroup {}

impl Action for RootGroup {
    type Output = RootGroupInfo;

    const NAME: &'static str = "rootGroup";
}

/// Migrates an org-based forge to the tree, if it is one (design D5): each org becomes a
/// top-level group with the same id and slug, its repositories keep their ids and Git host
/// locations, `org/<org>` placements become `group/<org>`, and subscribers' cursors move from
/// `org:<id>` to `group:<id>`. Every step is idempotent, and the `orgs` table is dropped only
/// in the transaction that completes the migration, so a crash part way re-runs it.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Migrate {
    /// Test support: fail after adopting the groups and before dropping `orgs`.
    #[cfg(feature = "legacy-org-seed")]
    #[serde(default)]
    pub fail_before_drop: bool,
}

/// What a [`Migrate`] did.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MigrationReport {
    /// The orgs turned into groups; 0 when there was nothing to migrate.
    pub groups: u32,
    /// The repositories they hold.
    pub repos: u32,
}

impl Action for Migrate {
    type Output = MigrationReport;

    const NAME: &'static str = "migrate";
}

/// Whether the forge still holds orgs that are not migrated.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct MigrationPending {}

impl Action for MigrationPending {
    type Output = bool;

    const NAME: &'static str = "migrationPending";
}

/// Names the pool new actors for `target` are created in: `group/<path>` covers the group and
/// everything below it, `repo/<path>` one repository. `None` removes the entry. Actors that
/// already exist stay where they are.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SetPlacement {
    /// `group/<path>` or `repo/<path>`.
    pub target: String,
    /// The Rivet pool.
    pub pool: Option<String>,
}

impl Action for SetPlacement {
    type Output = ();

    const NAME: &'static str = "setPlacement";
}

/// The pool for `target`: its own entry, else that of its nearest ancestor group with one, else
/// `None` for the default pool.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Placement {
    /// `group/<path>` or `repo/<path>`.
    pub target: String,
}

impl Action for Placement {
    type Output = Option<String>;

    const NAME: &'static str = "placement";
}

/// Adds a subscriber, or changes its pattern.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RegisterSubscriber {
    /// The subscriber.
    pub subscriber: SubscriberSpec,
}

impl Action for RegisterSubscriber {
    type Output = ();

    const NAME: &'static str = "registerSubscriber";
}

/// Every subscriber.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ListSubscribers {}

impl Action for ListSubscribers {
    type Output = Vec<SubscriberSpec>;

    const NAME: &'static str = "listSubscribers";
}

/// A published extension package. `id@version` names exactly one package.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PackageInfo {
    /// The extension id.
    pub id: String,
    /// The version.
    pub version: String,
    /// The digest of the package's contents in storage.
    pub digest: String,
    /// The manifest as published.
    pub manifest: serde_json::Value,
}

/// Registers a package already in storage. Publishing the same package again returns it;
/// publishing different contents under a published `id@version` is refused.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PublishPackage {
    /// The package.
    pub package: PackageInfo,
}

impl Action for PublishPackage {
    type Output = PackageInfo;

    const NAME: &'static str = "publishPackage";
}

/// Finds a published package.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PackageQuery {
    /// The extension id.
    pub id: String,
    /// The version.
    pub version: String,
}

impl Action for PackageQuery {
    type Output = Option<PackageInfo>;

    const NAME: &'static str = "package";
}

/// Every published package.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ListPackages {}

impl Action for ListPackages {
    type Output = Vec<PackageInfo>;

    const NAME: &'static str = "listPackages";
}

#[async_trait]
impl Actor for Forge {
    type Input = ();
    type Actions = ForgeActions;
    type Events = ();
    type ConnParams = ();
    type Action = action::Raw;

    crate::actors::note_callers!();

    async fn create(ctx: &Ctx<Self>) -> Result<Self> {
        apply_schema(ctx.sql(), EVENT_LOG_SCHEMA).await?;
        crate::actors::add_column(
            ctx.sql(),
            "installation_subscriptions",
            "project",
            "TEXT NOT NULL DEFAULT ''",
        )
        .await?;
        apply_schema(ctx.sql(), SCHEMA).await?;
        Ok(Self {
            outbox: Outbox::new(SOURCE.to_owned()),
        })
    }

    async fn on_start(self: Arc<Self>, ctx: Ctx<Self>) -> Result<()> {
        self.flush_later(&ctx).await;
        Ok(())
    }
}

crate::actors::action_set!(
    ForgeActions = [
        RootGroup,
        Migrate,
        MigrationPending,
        SetPlacement,
        Placement,
        RegisterSubscriber,
        ListSubscribers,
        ListRecipients,
        ListScopedRecipients,
        SubscribeInstallation,
        PublishPackage,
        PackageQuery,
        ListPackages,
        ReadEvents,
        Flush,
    ]
);

impl Forge {
    async fn flush_later(&self, ctx: &Ctx<Self>) {
        match forge_recipients(ctx).await {
            Ok(list) => self.outbox.flush_later(ctx, SubscriberSource::Known(list)),
            Err(error) => tracing::error!(%error, "could not list subscribers"),
        }
    }

    async fn placement_for(ctx: &Ctx<Self>, target: &str) -> Result<Option<String>> {
        let Some((_, path)) = parse_placement_target(target) else {
            bail!("placement target {target:?} is not group/<path> or repo/<path>");
        };
        let candidates = std::iter::once(target.to_owned())
            .chain(path.ancestors().map(|ancestor| format!("group/{ancestor}")));
        for candidate in candidates {
            let result = ctx
                .sql()
                .query(
                    "SELECT pool FROM placements WHERE target = ?",
                    Some(vec![param_text(candidate)]),
                )
                .await?;
            if let Some(row) = result.rows.first() {
                return Ok(Some(text(row, 0)?));
            }
        }
        Ok(None)
    }

    /// The root group's id, creating and initializing the root on first use.
    async fn root(ctx: &Ctx<Self>) -> Result<RootGroupInfo> {
        let id = ulid::Ulid::new().to_string().to_lowercase();
        ctx.sql()
            .execute(
                "INSERT OR IGNORE INTO root (id, group_id) VALUES (1, ?)",
                Some(vec![param_text(id)]),
            )
            .await?;
        let result = ctx
            .sql()
            .query("SELECT group_id, ready FROM root WHERE id = 1", None)
            .await?;
        let Some(row) = result.rows.first() else {
            bail!("the root group vanished while being created");
        };
        let info = RootGroupInfo { id: text(row, 0)? };
        if integer(row, 1)? == 0 {
            // As with every node: initialize first, then mark ready, so a retry reuses the id.
            group_handle(&ctx.client()?, &info.id, None)?
                .send(InitGroup {
                    id: info.id.clone(),
                    parent_id: None,
                    path: NodePath::root(),
                })
                .await?;
            ctx.sql()
                .execute("UPDATE root SET ready = 1 WHERE id = 1", None)
                .await?;
        }
        Ok(info)
    }

    async fn migrate(ctx: &Ctx<Self>, action: &Migrate) -> Result<MigrationReport> {
        if !table_exists(ctx.sql(), "orgs").await? {
            return Ok(MigrationReport::default());
        }
        let root = Self::root(ctx).await?;
        let client = ctx.client()?;
        let orgs = ctx
            .sql()
            .query("SELECT slug, id, pool, ready FROM orgs ORDER BY slug", None)
            .await?;
        // Subscribers keep a cursor per source. Moving each from `org:<id>` to `group:<id>`
        // before a group records anything keeps delivery going without a gap or a redelivery.
        let mut sources = Vec::with_capacity(orgs.rows.len());
        for row in &orgs.rows {
            let id = text(row, 1)?;
            sources.push((format!("org:{id}"), group_source(&id)));
        }
        for subscriber in subscribers(ctx).await? {
            let handle = subscriber_handle(&client, subscriber.name.as_str())?;
            for (from, to) in &sources {
                handle
                    .send(RenameSource {
                        from: from.clone(),
                        to: to.clone(),
                    })
                    .await?;
            }
        }

        let mut report = MigrationReport::default();
        for row in &orgs.rows {
            let slug: Slug = text(row, 0)?.parse()?;
            let id = text(row, 1)?;
            let pool = optional_text(row, 2)?;
            // A pending org is finished as a retried create would finish it: adopting creates
            // the group, and the root announces it because no `org.created` did.
            let announce = integer(row, 3)? == 0;
            let locations = group_handle(&client, &id, pool.clone())?
                .send(Adopt {
                    id: id.clone(),
                    slug: slug.clone(),
                    root_id: root.id.clone(),
                })
                .await?;
            report.groups += 1;
            report.repos += u32::try_from(locations.len())?;
            group_handle(&client, &root.id, None)?
                .send(AdoptChild {
                    slug,
                    id: id.clone(),
                    pool,
                    locations,
                    announce,
                })
                .await?;
        }

        #[cfg(feature = "legacy-org-seed")]
        if action.fail_before_drop {
            bail!("migration stopped before dropping orgs (fault injection)");
        }
        #[cfg(not(feature = "legacy-org-seed"))]
        let _ = action;

        let migrated = report.clone();
        crate::sql::run_tx(ctx.sql(), "finish_migration", move |tx| async move {
            let placed = tx
                .execute(
                    "SELECT target, pool FROM placements WHERE target LIKE 'org/%'",
                    None,
                )
                .await?;
            for row in &placed.rows {
                let target = text(row, 0)?;
                let group = format!("group/{}", &target["org/".len()..]);
                tx.execute(
                    "INSERT OR IGNORE INTO placements (target, pool) VALUES (?, ?)",
                    Some(vec![param_text(group), param_text(text(row, 1)?)]),
                )
                .await?;
                tx.execute(
                    "DELETE FROM placements WHERE target = ?",
                    Some(vec![param_text(target)]),
                )
                .await?;
            }
            tx.execute("DROP TABLE orgs", None).await?;
            let data = json!({ "groups": migrated.groups, "repos": migrated.repos });
            append(&tx, SOURCE, "forge.migrated", data).await?;
            Ok(())
        })
        .await?;
        tracing::info!(
            groups = report.groups,
            repos = report.repos,
            "migrated the forge's orgs to groups"
        );
        Ok(report)
    }
}

impl Handler<RootGroup> for Forge {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, _action: RootGroup) -> Result<RootGroupInfo> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "forge", RootGroup::NAME, async move {
            Self::root(&ctx).await
        })
        .await
    }
}

impl Handler<Migrate> for Forge {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: Migrate) -> Result<MigrationReport> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "forge", Migrate::NAME, async move {
            let report = Self::migrate(&ctx, &action).await?;
            if report.groups > 0 {
                self.flush_later(&ctx).await;
            }
            Ok(report)
        })
        .await
    }
}

impl Handler<MigrationPending> for Forge {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, _action: MigrationPending) -> Result<bool> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "forge", MigrationPending::NAME, async move {
            table_exists(ctx.sql(), "orgs").await
        })
        .await
    }
}

impl Handler<SetPlacement> for Forge {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: SetPlacement) -> Result<()> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "forge", SetPlacement::NAME, async move {
            if !valid_placement_target(&action.target) {
                bail!(
                    "placement target {:?} is not group/<path> or repo/<path>",
                    action.target
                );
            }
            crate::sql::run_tx(ctx.sql(), "set_placement", move |tx| async move {
                match &action.pool {
                    Some(pool) => {
                        tx.execute(
                            "INSERT INTO placements (target, pool) VALUES (?, ?)
                             ON CONFLICT (target) DO UPDATE SET pool = excluded.pool",
                            Some(vec![param_text(action.target.as_str()), param_text(pool)]),
                        )
                        .await?;
                    }
                    None => {
                        tx.execute(
                            "DELETE FROM placements WHERE target = ?",
                            Some(vec![param_text(action.target.as_str())]),
                        )
                        .await?;
                    }
                }
                let data = json!({ "target": action.target, "pool": action.pool });
                append(&tx, SOURCE, "placement.set", data).await?;
                Ok(())
            })
            .await?;
            self.flush_later(&ctx).await;
            Ok(())
        })
        .await
    }
}

impl Handler<Placement> for Forge {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: Placement) -> Result<Option<String>> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "forge", Placement::NAME, async move {
            if !valid_placement_target(&action.target) {
                bail!(
                    "placement target {:?} is not group/<path> or repo/<path>",
                    action.target
                );
            }
            Self::placement_for(&ctx, &action.target).await
        })
        .await
    }
}

impl Handler<RegisterSubscriber> for Forge {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: RegisterSubscriber) -> Result<()> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "forge", RegisterSubscriber::NAME, async move {
            self.handle_register_subscriber(ctx, action).await
        })
        .await
    }
}

impl Forge {
    async fn handle_register_subscriber(
        &self,
        ctx: Ctx<Self>,
        action: RegisterSubscriber,
    ) -> Result<()> {
        let subscriber = action.subscriber;
        let subscriber_name = subscriber.name.as_str().to_owned();
        crate::sql::run_tx(ctx.sql(), "register_subscriber", move |tx| async move {
            tx.execute(
                "INSERT INTO subscribers (name, pattern) VALUES (?, ?)
                 ON CONFLICT (name) DO UPDATE SET pattern = excluded.pattern",
                Some(vec![
                    param_text(subscriber.name.as_str()),
                    param_text(subscriber.pattern.as_str()),
                ]),
            )
            .await?;
            let data = json!({ "name": subscriber.name, "pattern": subscriber.pattern });
            append(&tx, SOURCE, "subscriber.registered", data).await?;
            Ok(())
        })
        .await?;
        // Ensure the subscriber actor exists before any outbox attempts `get_typed` delivery.
        let client = ctx.client()?;
        subscriber_handle(&client, &subscriber_name)?
            .send(Received { after: 0, limit: 1 })
            .await?;
        self.flush_later(&ctx).await;
        // The identity actor's events are forge-wide, so a new subscriber gets their history
        // now rather than with the next identity event.
        ctx.wait_until(async move {
            let flushed = match crate::identity_handle(&client) {
                Ok(identity) => identity.send(Flush {}).await,
                Err(error) => Err(error),
            };
            if let Err(error) = flushed {
                tracing::warn!(%error, "could not flush identity events to a new subscriber");
            }
        });
        Ok(())
    }
}

impl Handler<ListSubscribers> for Forge {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        _action: ListSubscribers,
    ) -> Result<Vec<SubscriberSpec>> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "forge", ListSubscribers::NAME, async move {
            subscribers(&ctx).await
        })
        .await
    }
}

impl Handler<PublishPackage> for Forge {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        action: PublishPackage,
    ) -> Result<PackageInfo> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "forge", PublishPackage::NAME, async move {
            let package = action.package;
            if let Some(existing) = package_row(&ctx, &package.id, &package.version).await? {
                if existing.digest != package.digest {
                    bail!(
                        "{}@{} is already published with other contents",
                        package.id,
                        package.version
                    );
                }
                return Ok(existing);
            }
            let stored = package.clone();
            crate::sql::run_tx(ctx.sql(), "publish_package", move |tx| async move {
                tx.execute(
                    "INSERT INTO packages (id, version, digest, manifest) VALUES (?, ?, ?, ?)",
                    Some(vec![
                        param_text(stored.id.as_str()),
                        param_text(stored.version.as_str()),
                        param_text(stored.digest.as_str()),
                        param_text(stored.manifest.to_string()),
                    ]),
                )
                .await?;
                let data = json!({
                    "id": stored.id,
                    "version": stored.version,
                    "digest": stored.digest,
                });
                append(&tx, SOURCE, "package.published", data).await?;
                Ok(())
            })
            .await?;
            self.flush_later(&ctx).await;
            Ok(package)
        })
        .await
    }
}

impl Handler<PackageQuery> for Forge {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        action: PackageQuery,
    ) -> Result<Option<PackageInfo>> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "forge", PackageQuery::NAME, async move {
            package_row(&ctx, &action.id, &action.version).await
        })
        .await
    }
}

impl Handler<ListPackages> for Forge {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        _action: ListPackages,
    ) -> Result<Vec<PackageInfo>> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "forge", ListPackages::NAME, async move {
            let result = ctx
                .sql()
                .query(
                    "SELECT id, version, digest, manifest FROM packages ORDER BY id, version",
                    None,
                )
                .await?;
            crate::sql::decode_rows(&result.rows)
        })
        .await
    }
}

async fn package_row(ctx: &Ctx<Forge>, id: &str, version: &str) -> Result<Option<PackageInfo>> {
    let result = ctx
        .sql()
        .query(
            "SELECT id, version, digest, manifest FROM packages WHERE id = ? AND version = ?",
            Some(vec![param_text(id), param_text(version)]),
        )
        .await?;
    crate::sql::decode_first(&result.rows)
}

impl crate::sql::FromRow for PackageInfo {
    fn from_row(row: &[rivetkit::ColumnValue]) -> Result<Self> {
        Ok(Self {
            id: text(row, 0)?,
            version: text(row, 1)?,
            digest: text(row, 2)?,
            manifest: serde_json::from_str(&text(row, 3)?)?,
        })
    }
}

impl Handler<ReadEvents> for Forge {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: ReadEvents) -> Result<Vec<Envelope>> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "forge", ReadEvents::NAME, async move {
            read(ctx.sql(), SOURCE, action.after, action.limit).await
        })
        .await
    }
}

impl Handler<Flush> for Forge {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, _action: Flush) -> Result<()> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "forge", Flush::NAME, async move {
            let list = forge_recipients(&ctx).await?;
            self.outbox.flush(&ctx, SubscriberSource::Known(list)).await
        })
        .await
    }
}

impl Handler<ListRecipients> for Forge {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        _action: ListRecipients,
    ) -> Result<Vec<Recipient>> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "forge", ListRecipients::NAME, async move {
            recipients(&ctx).await
        })
        .await
    }
}

impl Handler<ListScopedRecipients> for Forge {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        action: ListScopedRecipients,
    ) -> Result<ScopedRecipientsPage> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "forge", ListScopedRecipients::NAME, async move {
            scoped_recipients(&ctx, &action).await
        })
        .await
    }
}

impl Handler<SubscribeInstallation> for Forge {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: SubscribeInstallation) -> Result<()> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "forge", SubscribeInstallation::NAME, async move {
            // An upgrade usually keeps its subscriptions. Its sources then have nothing to send
            // that they would not send anyway, and waking them all for each of a repository's
            // projects is what overloads the engine.
            if subscribed(&ctx, &action).await? {
                return Ok(());
            }
            let (repo_id, project) = (action.repo_id.clone(), action.project.clone());
            crate::sql::run_tx(ctx.sql(), "subscribe_installation", move |tx| async move {
                tx.execute(
                    "DELETE FROM installation_subscriptions WHERE installation_id = ?",
                    Some(vec![param_text(action.installation_id.as_str())]),
                )
                .await?;
                for pattern in &action.patterns {
                    tx.execute(
                        "INSERT OR IGNORE INTO installation_subscriptions
                         (installation_id, pattern, repo_id, pool, project)
                         VALUES (?, ?, ?, ?, ?)",
                        Some(vec![
                            param_text(action.installation_id.as_str()),
                            param_text(pattern.as_str()),
                            param_text(action.repo_id.as_str()),
                            param_optional_text(action.pool.clone()),
                            param_text(action.project.as_str()),
                        ]),
                    )
                    .await?;
                }
                let data = json!({
                    "installation_id": action.installation_id,
                    "patterns": action.patterns,
                    "repo_id": action.repo_id,
                });
                append(&tx, SOURCE, "extension.subscribed", data).await?;
                Ok(())
            })
            .await?;
            self.flush_later(&ctx).await;
            // Wake the sources it receives events from, so it gets their history now.
            let client = ctx.client()?;
            ctx.wait_until(async move {
                use crate::clients::TypedClientExt;
                use rivetkit::client::GetOptions;

                let flushed = match client.get_typed::<crate::Repo>(
                    crate::actors::REPO,
                    [repo_id.as_str()],
                    GetOptions::default(),
                ) {
                    Ok(repo) => repo.send(FlushTree { project }).await,
                    Err(error) => Err(error),
                };
                if let Err(error) = flushed {
                    tracing::warn!(repo = %repo_id, %error,
                        "could not wake the sources of a new subscription");
                }
            });
            Ok(())
        })
        .await
    }
}

/// Whether the installation is subscribed exactly as `action` asks.
async fn subscribed(ctx: &Ctx<Forge>, action: &SubscribeInstallation) -> Result<bool> {
    let current = ctx
        .sql()
        .query(
            "SELECT pattern, repo_id, COALESCE(pool, ''), project
             FROM installation_subscriptions WHERE installation_id = ?",
            Some(vec![param_text(action.installation_id.as_str())]),
        )
        .await?;
    let pool = action.pool.as_deref().unwrap_or_default();
    let mut patterns = BTreeSet::new();
    for row in &current.rows {
        if text(row, 1)? != action.repo_id
            || text(row, 2)? != pool
            || text(row, 3)? != action.project
        {
            return Ok(false);
        }
        patterns.insert(text(row, 0)?);
    }
    let wanted: BTreeSet<String> = action
        .patterns
        .iter()
        .map(|pattern| pattern.as_str().to_owned())
        .collect();
    Ok(patterns == wanted)
}

/// Forge-wide recipients (the inbox and registered subscribers), without installation
/// subscriptions which never receive forge-wide events.
async fn forge_recipients(ctx: &Ctx<Forge>) -> Result<Vec<Recipient>> {
    let mut list = vec![Recipient::Inbox];
    list.extend(
        subscribers(ctx)
            .await?
            .into_iter()
            .map(|subscriber| Recipient::Store { subscriber }),
    );
    Ok(list)
}

async fn scoped_recipients(
    ctx: &Ctx<Forge>,
    query: &ListScopedRecipients,
) -> Result<ScopedRecipientsPage> {
    let limit = if query.limit == 0 {
        RECIPIENTS_PAGE_DEFAULT
    } else {
        query.limit.clamp(1, RECIPIENTS_PAGE_MAX)
    } as usize;
    let mut list = Vec::with_capacity(limit.min(64));

    let mut stage = query.cursor.clone();
    if stage.is_none() {
        list.push(Recipient::Inbox);
        if list.len() >= limit {
            return Ok(ScopedRecipientsPage {
                recipients: list,
                next_cursor: Some(RecipientCursor::Subscribers {
                    after_name: String::new(),
                }),
            });
        }
    }

    // Stage 1: forge-wide subscribers.
    if stage.is_none() || matches!(stage, Some(RecipientCursor::Subscribers { .. })) {
        let remaining = limit - list.len();
        let fetch = i64::try_from(remaining + 1)?;
        let rows = match &stage {
            Some(RecipientCursor::Subscribers { after_name }) => ctx
                .sql()
                .query(
                    "SELECT name, pattern FROM subscribers WHERE name > ? ORDER BY name LIMIT ?",
                    Some(vec![param_text(after_name.as_str()), param_integer(fetch)]),
                )
                .await?
                .rows,
            _ => {
                ctx.sql()
                    .query(
                        "SELECT name, pattern FROM subscribers ORDER BY name LIMIT ?",
                        Some(vec![param_integer(fetch)]),
                    )
                    .await?
                    .rows
            }
        };
        let has_more = rows.len() > remaining;
        let mut last_name = None;
        for row in rows.iter().take(remaining) {
            let name = text(row, 0)?;
            let subscriber = SubscriberSpec {
                name: name.parse()?,
                pattern: text(row, 1)?.parse()?,
            };
            last_name = Some(name);
            list.push(Recipient::Store { subscriber });
        }
        if has_more {
            return Ok(ScopedRecipientsPage {
                recipients: list,
                next_cursor: last_name
                    .map(|after_name| RecipientCursor::Subscribers { after_name }),
            });
        }
        // Subscribers exhausted; move on to scoped installations if `repo_id` is set.
        stage = None;
    }

    // Stage 2: repository-scoped installation subscriptions.
    let Some(repo_id) = query.repo_id.as_deref() else {
        return Ok(ScopedRecipientsPage {
            recipients: list,
            next_cursor: None,
        });
    };

    let remaining = limit.saturating_sub(list.len());
    if remaining == 0 {
        return Ok(ScopedRecipientsPage {
            recipients: list,
            next_cursor: Some(RecipientCursor::Installations {
                after_installation_id: String::new(),
            }),
        });
    }

    let own_installation = query.source.strip_prefix("extension:");
    let after = match stage {
        Some(RecipientCursor::Installations {
            after_installation_id,
        }) => after_installation_id,
        _ => String::new(),
    };
    let rows = ctx
        .sql()
        .query(
            &format!(
                "{INSTALLATION_RECIPIENTS}
                 WHERE repo_id = ?1 AND installation_id > ?2
                   AND (?3 IS NULL OR (installation_id != ?3 AND project = ?4))
                 GROUP BY installation_id ORDER BY installation_id LIMIT ?5"
            ),
            Some(vec![
                param_text(repo_id),
                param_text(after),
                param_optional_text(own_installation.map(str::to_owned)),
                param_text(query.project.as_str()),
                param_integer(i64::try_from(remaining + 1)?),
            ]),
        )
        .await?
        .rows;
    let has_more = rows.len() > remaining;
    let mut last = None;
    for row in rows.iter().take(remaining) {
        last = Some(text(row, 0)?);
        list.push(installation_recipient(row)?);
    }
    let next_cursor =
        last.filter(|_| has_more)
            .map(|after_installation_id| RecipientCursor::Installations {
                after_installation_id,
            });
    Ok(ScopedRecipientsPage {
        recipients: list,
        next_cursor,
    })
}

/// An installation with all its patterns; the columns [`installation_recipient`] reads.
const INSTALLATION_RECIPIENTS: &str =
    "SELECT installation_id, json_group_array(pattern), repo_id, pool, project
     FROM installation_subscriptions";

fn installation_recipient(row: &[rivetkit::ColumnValue]) -> Result<Recipient> {
    let patterns: Vec<String> = serde_json::from_str(&text(row, 1)?)?;
    Ok(Recipient::Installation {
        installation_id: text(row, 0)?,
        patterns: patterns
            .iter()
            .map(|pattern| Ok(pattern.parse()?))
            .collect::<Result<_>>()?,
        repo_id: text(row, 2)?,
        pool: optional_text(row, 3)?,
        project: text(row, 4)?,
    })
}

async fn recipients(ctx: &Ctx<Forge>) -> Result<Vec<Recipient>> {
    let mut list = forge_recipients(ctx).await?;
    let result = ctx
        .sql()
        .query(
            &format!("{INSTALLATION_RECIPIENTS} GROUP BY installation_id ORDER BY installation_id"),
            None,
        )
        .await?;
    for row in &result.rows {
        list.push(installation_recipient(row)?);
    }
    Ok(list)
}

async fn subscribers(ctx: &Ctx<Forge>) -> Result<Vec<SubscriberSpec>> {
    let result = ctx
        .sql()
        .query("SELECT name, pattern FROM subscribers ORDER BY name", None)
        .await?;
    result
        .rows
        .iter()
        .map(|row| {
            Ok(SubscriberSpec {
                name: text(row, 0)?.parse()?,
                pattern: text(row, 1)?.parse()?,
            })
        })
        .collect()
}

/// The kind and path a placement target names: `group/<path>` or `repo/<path>`.
fn parse_placement_target(target: &str) -> Option<(&str, NodePath)> {
    let (kind, path) = target.split_once('/')?;
    if !matches!(kind, "group" | "repo") {
        return None;
    }
    Some((kind, path.parse().ok()?))
}

/// Whether `target` names a placement: `group/<path>` or `repo/<path>`.
pub fn valid_placement_target(target: &str) -> bool {
    parse_placement_target(target).is_some()
}

#[cfg(test)]
mod tests {
    use super::valid_placement_target;

    #[test]
    fn placement_targets() {
        assert!(valid_placement_target("group/acme"));
        assert!(valid_placement_target("group/acme/platform"));
        assert!(valid_placement_target("repo/notes"));
        assert!(valid_placement_target("repo/acme/platform/api"));
        assert!(!valid_placement_target("acme"));
        assert!(!valid_placement_target("org/acme"));
        assert!(!valid_placement_target("repo/"));
        assert!(!valid_placement_target("group/Acme"));
        assert!(!valid_placement_target("group/acme/-/x"));
        assert!(!valid_placement_target("nonsense"));
    }
}
