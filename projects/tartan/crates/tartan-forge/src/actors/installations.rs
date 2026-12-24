//! A repository's installations: the plan of what runs on it and on each of its projects. They
//! come only from configuration. A push stores them all in one transaction and calls no extension
//! actor; each finds out from the next call or notice, which carries the plan's revision.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use anyhow::Result;
use rivetkit::SqliteTransaction;
use rivetkit::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::actors::extension::{Apply, Disable, InstallationSpec};
use crate::actors::issue_keys;
use crate::actors::repo::{Repo, RepoNode};
use crate::event_log::{append, append_all};
use crate::outbox::{Flush, Outbox, SubscriberSource};
use crate::plan::{PlanEntry, PlanRef, Registration, SETTINGS_CHANGED, Subscriber, WhoWants};
use crate::sql::{integer, optional_text, param_integer, param_optional_text, param_text, text};
use crate::{EventPattern, PackageInfo, PackageQuery, extension_handle, forge_handle};

/// The installations table. A removed installation keeps its row (disabled), so configuring it
/// again finds its id and its data. `project` is the name of the project the installation is
/// on, `''` for the repository's own.
pub(crate) const INSTALLATIONS_SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS issue_prefixes (
        prefix TEXT PRIMARY KEY,
        project TEXT NOT NULL
    );
    CREATE INDEX IF NOT EXISTS issue_prefixes_by_project ON issue_prefixes(project);
    CREATE TABLE IF NOT EXISTS installations (
        project TEXT NOT NULL DEFAULT '',
        extension_id TEXT NOT NULL,
        installation_id TEXT NOT NULL UNIQUE,
        version TEXT NOT NULL,
        digest TEXT NOT NULL,
        config TEXT NOT NULL,
        enabled INTEGER NOT NULL DEFAULT 0,
        root TEXT,
        registrations TEXT,
        revision INTEGER NOT NULL DEFAULT 0,
        sync TEXT,
        PRIMARY KEY (project, extension_id)
    );
";

/// Adds what [`INSTALLATIONS_SCHEMA`] has that a table made before the plan does not.
pub(crate) async fn upgrade(db: &rivetkit::SqliteDb) -> Result<()> {
    for (column, declaration) in [
        ("root", "TEXT"),
        ("registrations", "TEXT"),
        ("revision", "INTEGER NOT NULL DEFAULT 0"),
        ("sync", "TEXT"),
    ] {
        crate::actors::add_column(db, "installations", column, declaration).await?;
    }
    Ok(())
}

/// Moves an installations table made before projects (keyed by `extension_id` alone) to
/// [`INSTALLATIONS_SCHEMA`]; its installations are the repository's own. Run before the schema.
pub(crate) async fn migrate(db: &rivetkit::SqliteDb) -> Result<()> {
    if !crate::actors::table_exists(db, "installations").await? {
        return Ok(());
    }
    let columns = db.query("PRAGMA table_info(installations)", None).await?;
    let has_project = columns
        .rows
        .iter()
        .any(|row| text(row, 1).is_ok_and(|name| name == "project"));
    if has_project {
        return Ok(());
    }
    // One transaction: a migration stopped part way leaves the old table as it was.
    crate::sql::run_tx(db, "installations_projects", |tx| async move {
        for statement in [
            "ALTER TABLE installations RENAME TO installations_before_projects",
            "CREATE TABLE installations (
                 project TEXT NOT NULL DEFAULT '',
                 extension_id TEXT NOT NULL,
                 installation_id TEXT NOT NULL UNIQUE,
                 version TEXT NOT NULL,
                 digest TEXT NOT NULL,
                 config TEXT NOT NULL,
                 enabled INTEGER NOT NULL DEFAULT 0,
                 PRIMARY KEY (project, extension_id)
             )",
            "INSERT INTO installations
               (project, extension_id, installation_id, version, digest, config, enabled)
               SELECT '', extension_id, installation_id, version, digest, config, enabled
               FROM installations_before_projects",
            "DROP TABLE installations_before_projects",
        ] {
            tx.execute(statement, None).await?;
        }
        Ok(())
    })
    .await?;
    Ok(())
}

/// A project as installations on it know it.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ProjectRef {
    /// Its name.
    pub name: String,
    /// Its directory, relative to the repository root.
    pub root: String,
    /// The current CUE issue prefix. Absent on pre-prefix plans.
    #[serde(
        default,
        rename = "issuePrefix",
        skip_serializing_if = "Option::is_none"
    )]
    pub issue_prefix: Option<String>,
    /// The prefix reservations supplied to Issues alone.
    #[serde(
        default,
        rename = "issueAliases",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub issue_aliases: Vec<String>,
}

/// An extension installed on a repository or one of its projects.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstallationInfo {
    /// The project it is installed on, `""` for the repository itself.
    #[serde(default)]
    pub project: String,
    /// The installation's id: its extension actor's key.
    pub installation_id: String,
    /// The extension's id.
    pub extension_id: String,
    /// The installed version.
    pub version: String,
    /// The package digest.
    pub digest: String,
    /// The revision of the repository's plan in which it last changed.
    #[serde(default)]
    pub revision: i64,
}

impl InstallationInfo {
    /// The plan a call to the installation, on repository `repo_id`, is made with.
    pub fn plan(&self, repo_id: &str) -> PlanRef {
        PlanRef {
            repo_id: repo_id.to_owned(),
            revision: self.revision,
        }
    }
}

/// Finds the enabled installation of an extension on the repository or one of its projects.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct InstallationQuery {
    /// The extension's id.
    pub extension_id: String,
    /// The project, `""` for the repository's own installation.
    #[serde(default)]
    pub project: String,
}

impl Action for InstallationQuery {
    type Output = Option<InstallationInfo>;

    const NAME: &'static str = "installation";
}

/// The enabled installations of the repository (`project` empty) or of one project.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ListInstallations {
    /// The project, `""` for the repository's own installations.
    #[serde(default)]
    pub project: String,
}

impl Action for ListInstallations {
    type Output = Vec<InstallationInfo>;

    const NAME: &'static str = "listInstallations";
}

/// An extension the configuration installs.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Wanted {
    /// The version.
    pub(crate) version: String,
    /// The configuration the installation gets: its settings.
    pub(crate) config: Value,
}

/// The extensions a configuration names, as [`Plan::configure`] takes them.
pub(crate) fn wanted(
    extensions: BTreeMap<String, tartan_config::ExtensionEntry>,
) -> BTreeMap<String, Wanted> {
    extensions
        .into_iter()
        .map(|(id, entry)| {
            let wanted = Wanted {
                version: entry.version,
                config: entry.settings,
            };
            (id, wanted)
        })
        .collect()
}

/// The packages a push's configurations name, each looked up in the forge once.
pub(crate) struct Packages<'a> {
    available: &'a BTreeSet<String>,
    known: BTreeMap<String, Option<PackageInfo>>,
}

impl<'a> Packages<'a> {
    /// `available`: the deployment's packages, as `id@version`.
    pub(crate) fn new(available: &'a BTreeSet<String>) -> Self {
        Self {
            available,
            known: BTreeMap::new(),
        }
    }

    /// The available packages whose permissions are those of `area` (see
    /// [`tartan_config::access::extension_area`]).
    pub(crate) async fn of_area<A: Actor>(
        &mut self,
        ctx: &Ctx<A>,
        area: &str,
    ) -> Result<Vec<PackageInfo>> {
        let mut found = Vec::new();
        for name in self.available {
            let Some((id, version)) = name.split_once('@') else {
                continue;
            };
            if tartan_config::access::extension_area(id) != area {
                continue;
            }
            if !self.known.contains_key(name) {
                let package = package(ctx, id, version).await?;
                self.known.insert(name.clone(), package);
            }
            found.extend(self.known[name].clone());
        }
        Ok(found)
    }

    /// The package of each extension of `wanted`, or every reason to refuse the configuration: a
    /// package that is not available, or one whose `requires` it does not also install.
    pub(crate) async fn resolve<A: Actor>(
        &mut self,
        ctx: &Ctx<A>,
        wanted: &BTreeMap<String, Wanted>,
    ) -> Result<Result<BTreeMap<String, PackageInfo>, Vec<String>>> {
        let mut packages = BTreeMap::new();
        let mut problems = Vec::new();
        for (extension_id, want) in wanted {
            let name = format!("{extension_id}@{}", want.version);
            if !self.available.contains(&name) {
                problems.push(format!(
                    "{name} is not available: no module the deployment lists holds it"
                ));
                continue;
            }
            if !self.known.contains_key(&name) {
                let package = package(ctx, extension_id, &want.version).await?;
                self.known.insert(name.clone(), package);
            }
            match &self.known[&name] {
                None => problems.push(format!("{name} is not registered")),
                Some(package) => {
                    if extension_id == tartan_config::issues::ID
                        && !issue_keys::supported(&want.config, &package.manifest)
                    {
                        problems.push(format!("{name}: upgrade Issues before using settings.prefix or settings.closeFromCommits"));
                    }
                    problems.extend(missing_requirements(package, wanted));
                    packages.insert(extension_id.clone(), package.clone());
                }
            }
        }
        Ok(if problems.is_empty() {
            Ok(packages)
        } else {
            Err(problems)
        })
    }
}

async fn package<A: Actor>(ctx: &Ctx<A>, id: &str, version: &str) -> Result<Option<PackageInfo>> {
    forge_handle(&ctx.client()?)?
        .send(PackageQuery {
            id: id.to_owned(),
            version: version.to_owned(),
        })
        .await
}

/// What an extension actor has yet to be told in the background: nothing it needs for its next
/// call, which carries the plan's revision anyway.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Sync {
    /// It was removed: its deploy keys and queued branch updates go, and its issues count no more.
    Disable,
    /// It is back: its issues count again.
    Apply,
}

impl Sync {
    fn as_str(self) -> &'static str {
        match self {
            Self::Disable => "disable",
            Self::Apply => "apply",
        }
    }
}

/// The repository's plan, being changed by a push. Nothing is stored, and nobody is told, before
/// [`Changes::store`].
pub(crate) struct Plan {
    rows: BTreeMap<(String, String), Row>,
    revision: i64,
    now_ms: i64,
    changes: Changes,
}

/// What a push changes: the rows and the events to store in one transaction.
#[derive(Debug, Default)]
pub(crate) struct Changes {
    own: Option<Applied>,
    reservations: Vec<Value>,
    rows: Vec<Value>,
    events: Vec<(String, Value)>,
    // The changed installations that registered for `settings.changed`.
    told: Vec<String>,
}

impl Plan {
    /// The plan as it is. The caller holds the repository's reconcile lock until it has stored
    /// the changes.
    pub(crate) async fn load<A: Actor>(ctx: &Ctx<A>) -> Result<Self> {
        // An installation from before the plan keeps getting the events it always got, also when
        // this push gives it another version.
        backfill(ctx).await?;
        let result = ctx
            .sql()
            .query(format!("SELECT {ROW_COLUMNS} FROM installations"), None)
            .await?;
        let rows = result
            .rows
            .iter()
            .map(|row| {
                row_from(row).map(|row| {
                    let key = (row.info.project.clone(), row.info.extension_id.clone());
                    (key, row)
                })
            })
            .collect::<Result<BTreeMap<_, _>>>()?;
        Ok(Self::new(rows, crate::sql::now_ms()))
    }

    fn new(rows: BTreeMap<(String, String), Row>, now_ms: i64) -> Self {
        Self {
            revision: 1 + rows
                .values()
                .map(|row| row.info.revision)
                .max()
                .unwrap_or(0),
            rows,
            now_ms,
            changes: Changes::default(),
        }
    }

    /// Stores `applied`, the rest of the repository's own configuration, with the plan.
    pub(crate) fn apply(&mut self, applied: Applied) {
        self.changes.own = Some(applied);
    }

    /// The projects that have enabled installations.
    pub(crate) fn projects(&self) -> BTreeSet<String> {
        self.rows
            .values()
            .filter(|row| row.enabled && !row.info.project.is_empty())
            .map(|row| row.info.project.clone())
            .collect()
    }

    /// Store an uncontested first claim with this project's plan and events.
    pub(crate) fn reserve(&mut self, prefix: &str, project: &str) {
        self.changes
            .reservations
            .push(json!({"prefix":prefix,"project":project}));
    }

    /// Makes the installations of the repository (`project` `None`) or of a project match
    /// `wanted`, its configuration at commit `sha`, whose `packages` were resolved.
    ///
    /// A removed installation keeps its row, disabled, so configuring it again finds its data.
    pub(crate) fn configure(
        &mut self,
        project: Option<&ProjectRef>,
        sha: &str,
        wanted: &BTreeMap<String, Wanted>,
        packages: &BTreeMap<String, PackageInfo>,
    ) -> Result<()> {
        let scope = project.map_or("", |project| project.name.as_str());
        let root = project.map(|project| project.root.clone());
        // A prefix change affects sibling views even when their own CUE did not change.
        let old_issues = self
            .rows
            .get(&(scope.to_owned(), tartan_config::issues::ID.into()))
            .filter(|r| r.enabled)
            .map(|r| serde_json::from_str::<Value>(&r.config))
            .transpose()?;
        let keys_changed = project.is_some()
            && old_issues.as_ref().and_then(|v| v["prefix"].as_str()) != issue_keys::prefix(wanted);
        let mut summary = Vec::new();
        for extension_id in install_order(packages) {
            let Some(want) = wanted.get(&extension_id) else {
                continue;
            };
            let package = &packages[&extension_id];
            let key = (scope.to_owned(), extension_id.clone());
            let current = self.rows.get(&key);
            let config = want.config.to_string();
            let change = match current {
                Some(row) if row.enabled && row.info.digest != package.digest => Some("upgraded"),
                Some(row) if row.enabled && row.config != config => Some("configured"),
                // A project that moved: its installations are told the new directory.
                Some(row)
                    if row.enabled && (keys_changed || (row.root != root && project.is_some())) =>
                {
                    None
                }
                Some(row) if row.enabled => continue,
                _ => Some("installed"),
            };
            let before = current
                .filter(|row| row.enabled)
                .and_then(|row| row.registrations.as_deref())
                .unwrap_or_default();
            let row = Row {
                info: InstallationInfo {
                    project: scope.to_owned(),
                    installation_id: current.map_or_else(
                        || ulid::Ulid::new().to_string().to_lowercase(),
                        |row| row.info.installation_id.clone(),
                    ),
                    extension_id: extension_id.clone(),
                    version: package.version.clone(),
                    digest: package.digest.clone(),
                    revision: self.revision,
                },
                config,
                enabled: true,
                root: root.clone(),
                registrations: Some(registrations(
                    &package.manifest,
                    before,
                    self.now_ms,
                    project.is_none(),
                )?),
            };
            let sync = current.filter(|row| !row.enabled).map(|_| Sync::Apply);
            if let Some(change) = change {
                self.changes.record(change, &row.info, project, sha);
                summary.push(json!({ "extension_id": extension_id, "change": change }));
            }
            self.set(key, row, sync);
        }

        let removed: Vec<_> = self
            .rows
            .iter()
            .filter(|((project, extension_id), row)| {
                row.enabled && project == scope && !packages.contains_key(extension_id)
            })
            .map(|(key, row)| (key.clone(), row.clone()))
            .collect();
        for (key, mut row) in removed {
            row.enabled = false;
            row.info.revision = self.revision;
            self.changes.record("uninstalled", &row.info, project, sha);
            summary.push(json!({ "extension_id": row.info.extension_id, "change": "uninstalled" }));
            self.set(key, row, Some(Sync::Disable));
        }

        let mut data = json!({ "sha": sha, "changes": summary });
        if let Some(project) = project {
            data["project"] = json!(project.name);
        }
        self.changes
            .events
            .push(("config.applied".to_owned(), data));
        Ok(())
    }

    /// Records that a project's configuration at `sha` was refused; its installations stay.
    pub(crate) fn refuse(&mut self, project: &str, sha: &str, problems: &[String]) {
        self.changes.events.push((
            "config.refused".to_owned(),
            json!({ "sha": sha, "problems": problems, "project": project }),
        ));
    }

    fn set(&mut self, key: (String, String), row: Row, sync: Option<Sync>) {
        self.changes.rows.push(json!({
            "project": row.info.project,
            "extension_id": row.info.extension_id,
            "installation_id": row.info.installation_id,
            "version": row.info.version,
            "digest": row.info.digest,
            "config": row.config,
            "enabled": i64::from(row.enabled),
            "root": row.root,
            "registrations": row.registrations.as_ref().map(|r| json!(r).to_string()),
            "revision": row.info.revision,
            "sync": sync.map(Sync::as_str),
        }));
        let registered = row
            .registrations
            .iter()
            .flatten()
            .any(|registration| registration.event.matches(SETTINGS_CHANGED));
        if row.enabled && registered {
            self.changes.told.push(row.info.installation_id.clone());
        }
        self.rows.insert(key, row);
    }

    /// What changed.
    pub(crate) fn finish(self, sha: &str) -> Changes {
        let mut changes = self.changes;
        if !changes.told.is_empty() {
            let data = json!({ "sha": sha, "installations": changes.told });
            changes.events.push((SETTINGS_CHANGED.to_owned(), data));
        }
        changes
    }
}

impl Changes {
    fn record(
        &mut self,
        change: &str,
        info: &InstallationInfo,
        project: Option<&ProjectRef>,
        sha: &str,
    ) {
        let mut data = json!({
            "extension_id": info.extension_id,
            "installation_id": info.installation_id,
            "version": info.version,
            "sha": sha,
        });
        if let Some(project) = project {
            data["project"] = json!(project.name);
        }
        self.events.push((format!("extension.{change}"), data));
    }

    /// Stores the rows and the events in the push's transaction, in as many statements for a
    /// hundred projects as for two unless they are large.
    pub(crate) async fn store(self, tx: &SqliteTransaction) -> Result<()> {
        crate::sql::insert_json(
            tx,
            "INSERT INTO issue_prefixes(prefix,project)
            SELECT value ->> 'prefix',value ->> 'project' FROM json_each(?)",
            self.reservations,
        )
        .await?;
        if let Some(own) = self.own {
            own.store(tx).await?;
        }
        crate::sql::insert_json(
            tx,
            "INSERT INTO installations
               (project, extension_id, installation_id, version, digest, config, enabled, root,
                registrations, revision, sync)
             SELECT value ->> 'project', value ->> 'extension_id', value ->> 'installation_id',
                    value ->> 'version', value ->> 'digest', value ->> 'config',
                    value ->> 'enabled', value ->> 'root', value ->> 'registrations',
                    value ->> 'revision', value ->> 'sync'
             FROM json_each(?) WHERE true
             ON CONFLICT (project, extension_id) DO UPDATE SET version = excluded.version,
               digest = excluded.digest, config = excluded.config, enabled = excluded.enabled,
               root = excluded.root, registrations = excluded.registrations,
               revision = excluded.revision, sync = COALESCE(excluded.sync, sync)",
            self.rows,
        )
        .await?;
        append_all(tx, self.events).await
    }
}

/// The configuration of the repository itself that is stored with its installations.
#[derive(Debug)]
pub(crate) struct Applied {
    /// The commit.
    pub(crate) sha: String,
    /// The signing rule, which becomes the one in force; none removes it.
    pub(crate) signing: Option<String>,
    /// Whether only members may read the repository.
    pub(crate) private: bool,
    /// The repository's image file.
    pub(crate) image: Option<String>,
    /// Who else may do what in it, as JSON.
    pub(crate) access: String,
}

impl Applied {
    /// Stores it. `signing_rule.config_commit` becomes the commit only when the rule changes.
    async fn store(self, tx: &SqliteTransaction) -> Result<()> {
        let sha = self.sha;
        tx.execute(
            "INSERT OR REPLACE INTO repo_visibility (id, private) VALUES (1, ?)",
            Some(vec![param_integer(i64::from(self.private))]),
        )
        .await?;
        tx.execute(
            "INSERT OR REPLACE INTO repo_image (id, url, sha) VALUES (1, ?, ?)",
            Some(vec![
                param_optional_text(self.image),
                param_text(sha.as_str()),
            ]),
        )
        .await?;
        crate::actors::repo_access::store(tx, self.access).await?;
        match self.signing {
            Some(rule) => {
                tx.execute(
                    "INSERT INTO signing_rule (id, rule, config_commit) VALUES (1, ?, ?)
                     ON CONFLICT (id) DO UPDATE SET
                       config_commit = CASE WHEN signing_rule.rule = excluded.rule
                         THEN signing_rule.config_commit ELSE excluded.config_commit END,
                       rule = excluded.rule",
                    Some(vec![param_text(rule), param_text(sha.as_str())]),
                )
                .await?;
            }
            None => {
                tx.execute("DELETE FROM signing_rule WHERE id = 1", None)
                    .await?;
            }
        }
        tx.execute(
            "INSERT INTO config_applied (id, sha) VALUES (1, ?)
             ON CONFLICT (id) DO UPDATE SET sha = excluded.sha",
            Some(vec![param_text(sha)]),
        )
        .await?;
        Ok(())
    }
}

/// Fills in what installations made before the plan held their events registered for. They
/// received their sources' events from the start, so they keep all of them.
pub(crate) async fn backfill<A: Actor>(ctx: &Ctx<A>) -> Result<()> {
    let missing = ctx
        .sql()
        .query(
            "SELECT DISTINCT extension_id, version, project = '' FROM installations
             WHERE registrations IS NULL AND enabled = 1",
            None,
        )
        .await?;
    let mut found = Vec::new();
    for row in &missing.rows {
        let (id, version) = (text(row, 0)?, text(row, 1)?);
        let Some(package) = package(ctx, &id, &version).await? else {
            tracing::warn!(extension = %id, %version, "an installed package is not registered");
            continue;
        };
        let repository = integer(row, 2)? != 0;
        let registrations = registrations(&package.manifest, &[], 0, repository)?;
        found.push(json!({
            "id": id, "version": version, "repository": repository, "registrations": json!(registrations).to_string(),
        }));
    }
    if !found.is_empty() {
        ctx.sql()
            .execute(
                "UPDATE installations SET registrations = package.value ->> 'registrations'
                 FROM json_each(?) AS package
                 WHERE installations.registrations IS NULL
                   AND installations.extension_id = package.value ->> 'id'
                   AND (installations.project = '') = (package.value ->> 'repository')
                   AND installations.version = package.value ->> 'version'",
                Some(vec![param_text(Value::Array(found).to_string())]),
            )
            .await?;
    }
    Ok(())
}

/// The installation `installation_id` as the plan has it, if it is enabled.
pub(crate) async fn entry(
    ctx: &Ctx<Repo>,
    node: &RepoNode,
    repo_id: &str,
    installation_id: &str,
) -> Result<Option<PlanEntry>> {
    let result = ctx
        .sql()
        .query(
            format!(
                "SELECT {ROW_COLUMNS} FROM installations WHERE installation_id = ? AND enabled = 1"
            ),
            Some(vec![param_text(installation_id)]),
        )
        .await?;
    let Some(row) = result.rows.first() else {
        return Ok(None);
    };
    let row = row_from(row)?;
    let mut project = match (row.info.project.as_str(), row.root) {
        ("", _) => None,
        (name, Some(root)) => Some(ProjectRef {
            name: name.to_owned(),
            root,
            ..Default::default()
        }),
        // Installed before the plan held roots.
        (name, None) => crate::actors::projects::present(ctx)
            .await?
            .into_iter()
            .find(|project| project.name == name),
    };
    if let Some(project) = &mut project {
        issue_keys::decorate(ctx, project, &row.info.extension_id).await?;
    }
    let registrations = row.registrations.unwrap_or_default();
    let sources = if registrations
        .iter()
        .any(|registration| registration.history)
    {
        sources(ctx, repo_id, &row.info).await?
    } else {
        Vec::new()
    };
    Ok(Some(PlanEntry {
        revision: row.info.revision,
        registrations,
        sources,
        spec: InstallationSpec {
            installation_id: row.info.installation_id,
            extension_id: row.info.extension_id,
            version: row.info.version,
            digest: row.info.digest,
            config: row.config,
            parent_id: node.parent_id.clone(),
            repo_id: repo_id.to_owned(),
            path: node.path.to_string(),
            project,
        },
    }))
}

/// The sources of the events an installation may receive: the repository, its CI ledger and the
/// other installations in its scope.
async fn sources<A: Actor>(
    ctx: &Ctx<A>,
    repo_id: &str,
    info: &InstallationInfo,
) -> Result<Vec<String>> {
    let mut sources = vec![format!("repo:{repo_id}"), format!("ci_ledger:{repo_id}")];
    let others = list(ctx, &info.project).await?;
    sources.extend(
        others
            .iter()
            .filter(|other| other.installation_id != info.installation_id)
            .map(|other| format!("extension:{}", other.installation_id)),
    );
    Ok(sources)
}

/// The enabled installations that registered for what a source recorded.
pub(crate) async fn who_wants<A: Actor>(
    ctx: &Ctx<A>,
    repo_id: &str,
    asked: &WhoWants,
) -> Result<Vec<Subscriber>> {
    let result = ctx
        .sql()
        .query(
            format!(
                "SELECT {ROW_COLUMNS} FROM installations WHERE enabled = 1 AND registrations != '[]'
                 ORDER BY project, extension_id"
            ),
            None,
        )
        .await?;
    let pool = ctx.inner().client_pool_name().map(str::to_owned);
    let mut subscribers = Vec::new();
    for row in &result.rows {
        let row = row_from(row)?;
        if registered(&row, asked) {
            subscribers.push(Subscriber {
                plan: row.info.plan(repo_id),
                installation_id: row.info.installation_id,
                pool: pool.clone(),
            });
        }
    }
    Ok(subscribers)
}

/// Whether the installation registered for something of what `asked` recorded in its scope.
fn registered(row: &Row, asked: &WhoWants) -> bool {
    let project = row.info.project.as_str();
    if asked.source.strip_prefix("extension:") == Some(row.info.installation_id.as_str())
        || asked.project.as_deref().is_some_and(|own| own != project)
    {
        return false;
    }
    if asked.everyone {
        return true;
    }
    asked.kinds.iter().any(|recorded| {
        (project.is_empty()
            || recorded
                .project
                .as_deref()
                .is_none_or(|named| named == project))
            && row
                .registrations
                .iter()
                .flatten()
                .any(|registration| registration.event.matches(&recorded.kind))
    })
}

/// How many extension actors are told of a change at once.
const SYNC_CONCURRENCY: usize = 8;

/// Tells the extensions that were removed, or are back, so in the background of the push. Fails
/// when one could not be told, and leaves only those for the next attempt.
pub(crate) async fn sync<A: Actor>(ctx: &Ctx<A>, repo_id: &str) -> Result<()> {
    let result = ctx
        .sql()
        .query(
            "SELECT installation_id, revision, enabled FROM installations WHERE sync IS NOT NULL",
            None,
        )
        .await?;
    let client = ctx.client()?;
    let pool = ctx.inner().client_pool_name().map(str::to_owned);
    let mut told = Vec::new();
    let mut failed = None;
    let mut rows = result.rows.iter().peekable();
    while rows.peek().is_some() {
        let mut calls = tokio::task::JoinSet::new();
        for row in rows.by_ref().take(SYNC_CONCURRENCY) {
            let (id, enabled) = (text(row, 0)?, integer(row, 2)? != 0);
            let plan = PlanRef {
                repo_id: repo_id.to_owned(),
                revision: integer(row, 1)?,
            };
            let extension = extension_handle(&client, &id, pool.clone())?;
            calls.spawn(async move {
                let done = json!({ "id": id, "revision": plan.revision });
                let answer = if enabled {
                    extension.send(Apply { plan }).await
                } else {
                    extension.send(Disable { plan: Some(plan) }).await
                };
                answer
                    .map(|()| done)
                    .map_err(|error| error.context(format!("installation {id}")))
            });
        }
        while let Some(answer) = calls.join_next().await {
            match answer? {
                Ok(done) => told.push(done),
                Err(error) => failed = Some(error),
            }
        }
    }
    if !told.is_empty() {
        ctx.sql()
            .execute(
                "UPDATE installations SET sync = NULL FROM json_each(?) AS told
                 WHERE installations.installation_id = told.value ->> 'id'
                   AND installations.revision = told.value ->> 'revision'",
                Some(vec![param_text(Value::Array(told).to_string())]),
            )
            .await?;
    }
    failed.map_or(Ok(()), Err)
}

/// Records that the configuration at `sha` of the repository (`project` empty) or of a project
/// was refused, and why; nothing else changes.
pub(crate) async fn refuse<A>(
    ctx: &Ctx<A>,
    outbox: &Arc<Outbox>,
    source: &str,
    sha: &str,
    project: &str,
    problems: Vec<String>,
) -> Result<()>
where
    A: Actor + Handler<Flush>,
{
    let mut data = json!({ "sha": sha, "problems": problems });
    if !project.is_empty() {
        data["project"] = json!(project);
    }
    let source = source.to_owned();
    crate::sql::run_tx(ctx.sql(), "config_refused", move |tx| async move {
        append(&tx, &source, "config.refused", data).await?;
        Ok(())
    })
    .await?;
    outbox.flush_later(ctx, SubscriberSource::Forge);
    Ok(())
}

/// A problem for each extension `package`'s manifest `requires` that `wanted` does not install.
fn missing_requirements(package: &PackageInfo, wanted: &BTreeMap<String, Wanted>) -> Vec<String> {
    package.manifest["requires"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|required| !wanted.contains_key(*required))
        .map(|required| {
            format!(
                "{} requires {required}, which the configuration does not install",
                package.id
            )
        })
        .collect()
}

/// The extensions of `packages` in the order they are initialised: each after the extensions
/// its manifest `requires`, otherwise by id.
fn install_order(packages: &BTreeMap<String, PackageInfo>) -> Vec<String> {
    fn visit(
        id: &str,
        packages: &BTreeMap<String, PackageInfo>,
        visiting: &mut BTreeSet<String>,
        order: &mut Vec<String>,
    ) {
        if order.iter().any(|done| done == id) || !visiting.insert(id.to_owned()) {
            return;
        }
        if let Some(package) = packages.get(id) {
            for required in package.manifest["requires"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                visit(required, packages, visiting, order);
            }
            order.push(id.to_owned());
        }
    }
    let mut order = Vec::new();
    let mut visiting = BTreeSet::new();
    for id in packages.keys() {
        visit(id, packages, &mut visiting, &mut order);
    }
    order
}

/// What a manifest registers for, with when: `now_ms` for a pattern that is not among `before`,
/// those of the installation so far. One that only now asks for history does not go back.
fn registrations(
    manifest: &Value,
    before: &[Registration],
    now_ms: i64,
    repository: bool,
) -> Result<Vec<Registration>> {
    let mut registrations = Vec::new();
    for entry in manifest["subscribe"].as_array().into_iter().flatten() {
        if !repository && entry["repositoryOnly"] == true {
            continue;
        }
        let Some(event) = entry["event"].as_str() else {
            continue;
        };
        let event: EventPattern = event.parse()?;
        let known = before
            .iter()
            .find(|registration| registration.event == event);
        registrations.push(known.cloned().unwrap_or_else(|| Registration {
            event,
            history: entry["history"].as_bool().unwrap_or_default(),
            // The push's own `settings.changed`, recorded in the same millisecond, goes to it.
            listed_at: (now_ms - 1).max(0),
        }));
    }
    Ok(registrations)
}

#[derive(Clone, Debug)]
struct Row {
    info: InstallationInfo,
    config: String,
    enabled: bool,
    // The project's directory.
    root: Option<String>,
    // What it registered for; `None` for an installation made before the plan held it.
    registrations: Option<Vec<Registration>>,
}

fn row_from(row: &[rivetkit::ColumnValue]) -> Result<Row> {
    Ok(Row {
        info: InstallationInfo {
            extension_id: text(row, 0)?,
            installation_id: text(row, 1)?,
            version: text(row, 2)?,
            digest: text(row, 3)?,
            project: text(row, 6)?,
            revision: integer(row, 7)?,
        },
        config: text(row, 4)?,
        enabled: integer(row, 5)? != 0,
        root: optional_text(row, 8)?,
        registrations: optional_text(row, 9)?
            .map(|json| serde_json::from_str(&json))
            .transpose()?,
    })
}

const ROW_COLUMNS: &str = "extension_id, installation_id, version, digest, config, enabled,
    project, revision, root, registrations";

async fn row<A: Actor>(ctx: &Ctx<A>, project: &str, extension_id: &str) -> Result<Option<Row>> {
    let result = ctx
        .sql()
        .query(
            format!(
                "SELECT {ROW_COLUMNS} FROM installations WHERE project = ? AND extension_id = ?"
            ),
            Some(vec![param_text(project), param_text(extension_id)]),
        )
        .await?;
    result.rows.first().map(|r| row_from(r)).transpose()
}

/// The enabled installations of `project` (`""`: the repository's own), or of every scope.
async fn enabled_rows<A: Actor>(ctx: &Ctx<A>, project: Option<&str>) -> Result<Vec<Row>> {
    let result = match project {
        Some(project) => {
            ctx.sql()
                .query(
                    format!(
                        "SELECT {ROW_COLUMNS} FROM installations WHERE enabled = 1 AND project = ?
                         ORDER BY extension_id"
                    ),
                    Some(vec![param_text(project)]),
                )
                .await?
        }
        None => {
            ctx.sql()
                .query(
                    format!(
                        "SELECT {ROW_COLUMNS} FROM installations WHERE enabled = 1
                         ORDER BY project, extension_id"
                    ),
                    None,
                )
                .await?
        }
    };
    result.rows.iter().map(|r| row_from(r)).collect()
}

/// The enabled installation of `extension_id` on `project` (`""`: the repository).
pub(crate) async fn ready<A: Actor>(
    ctx: &Ctx<A>,
    project: &str,
    extension_id: &str,
) -> Result<Option<InstallationInfo>> {
    Ok(row(ctx, project, extension_id)
        .await?
        .filter(|row| row.enabled)
        .map(|row| row.info))
}

/// Every installation of every scope, disabled ones included.
pub(crate) async fn all<A: Actor>(ctx: &Ctx<A>) -> Result<Vec<InstallationInfo>> {
    let result = ctx
        .sql()
        .query(
            format!("SELECT {ROW_COLUMNS} FROM installations ORDER BY project, extension_id"),
            None,
        )
        .await?;
    result
        .rows
        .iter()
        .map(|r| row_from(r).map(|row| row.info))
        .collect()
}

/// The enabled installations of `project` (`""`: the repository's own).
pub(crate) async fn list<A: Actor>(ctx: &Ctx<A>, project: &str) -> Result<Vec<InstallationInfo>> {
    Ok(enabled_rows(ctx, Some(project))
        .await?
        .into_iter()
        .map(|row| row.info)
        .collect())
}

/// Every enabled installation, of the repository and of every project.
pub(crate) async fn list_all<A: Actor>(ctx: &Ctx<A>) -> Result<Vec<InstallationInfo>> {
    Ok(enabled_rows(ctx, None)
        .await?
        .into_iter()
        .map(|row| row.info)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_repository_subscribes_to_pushes_for_issues() {
        let manifest = json!({"subscribe":[
            {"event":"ref.updated","repositoryOnly":true},
            {"event":"x.build.schedule.*","history":true}
        ]});
        let root = registrations(&manifest, &[], 10, true).expect("root");
        let project = registrations(&manifest, &[], 10, false).expect("project");
        assert_eq!(root.len(), 2);
        assert_eq!(project.len(), 1);
        assert!(project[0].history);
        assert_eq!(root[1], project[0]);
    }

    fn package(id: &str, requires: Value) -> PackageInfo {
        PackageInfo {
            id: id.to_owned(),
            version: "0.1.0".to_owned(),
            digest: "d".to_owned(),
            manifest: json!({ "id": id, "requires": requires }),
        }
    }

    fn wanted(ids: &[&str]) -> BTreeMap<String, Wanted> {
        ids.iter()
            .map(|id| {
                let want = Wanted {
                    version: "0.1.0".to_owned(),
                    config: json!({}),
                };
                ((*id).to_owned(), want)
            })
            .collect()
    }

    #[test]
    fn changing_a_prefix_refreshes_siblings_without_reinstalling_them() {
        let id = tartan_config::issues::ID;
        let board = "kanban.tartan.rawkode.academy";
        let site = ProjectRef {
            name: "site".into(),
            root: "www".into(),
            ..ProjectRef::default()
        };
        let packages = [id, board]
            .map(|name| (name.to_owned(), package(name, json!([]))))
            .into_iter()
            .collect();
        let mut settings = wanted(&[id, board]);
        let mut plan = Plan::new(BTreeMap::new(), 1);
        plan.configure(Some(&site), "one", &settings, &packages)
            .expect("unprefixed project");
        let key = (site.name.clone(), board.to_owned());
        let original = plan.rows[&key].info.installation_id.clone();

        for (sha, config) in [
            ("two", json!({"prefix":"WEB"})),
            ("three", json!({"prefix":"SITE"})),
            ("four", json!({})),
        ] {
            let previous = plan.rows[&key].info.revision;
            settings.get_mut(id).expect("Issues").config = config;
            plan = Plan::new(plan.rows, 2);
            plan.configure(Some(&site), sha, &settings, &packages)
                .expect("prefix update");
            assert_eq!(plan.rows[&key].info.installation_id, original);
            assert!(plan.rows[&key].info.revision > previous);
            assert_eq!(plan.changes.rows.len(), 2);
            assert_eq!(
                plan.changes.events.last().expect("config applied").1["changes"],
                json!([{"extension_id":id,"change":"configured"}])
            );
        }
        plan = Plan::new(plan.rows, 3);
        plan.configure(Some(&site), "five", &settings, &packages)
            .expect("unchanged");
        assert!(plan.changes.rows.is_empty());
    }

    #[test]
    fn required_extensions_are_initialised_first() {
        let packages: BTreeMap<String, PackageInfo> = [
            package("a.board", json!(["z.issues"])),
            package("m.reports", json!(["a.board", "z.issues"])),
            package("z.issues", Value::Null),
            package("b.loop", json!(["c.loop"])),
            package("c.loop", json!(["b.loop"])),
        ]
        .into_iter()
        .map(|p| (p.id.clone(), p))
        .collect();
        assert_eq!(
            install_order(&packages),
            vec!["z.issues", "a.board", "c.loop", "b.loop", "m.reports"]
        );
    }

    #[test]
    fn requirements_must_be_installed_by_the_same_configuration() {
        let kanban = package(
            "kanban.tartan.rawkode.academy",
            json!(["issues.tartan.rawkode.academy"]),
        );
        assert!(
            missing_requirements(
                &kanban,
                &wanted(&[
                    "kanban.tartan.rawkode.academy",
                    "issues.tartan.rawkode.academy"
                ])
            )
            .is_empty()
        );
        assert_eq!(
            missing_requirements(&kanban, &wanted(&["kanban.tartan.rawkode.academy"])),
            vec![
                "kanban.tartan.rawkode.academy requires issues.tartan.rawkode.academy, which the configuration does not install"
            ]
        );
        let alone = package("issues.tartan.rawkode.academy", Value::Null);
        assert!(
            missing_requirements(&alone, &wanted(&["issues.tartan.rawkode.academy"])).is_empty()
        );
    }
}
