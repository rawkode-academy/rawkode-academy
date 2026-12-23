//! A repository's installations. They come only from configuration: the repository actor
//! reconciles its `installations` table, and the extension actors behind it, with the
//! extensions its committed package `tartan` names.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use crate::clients::TypedClientExt;
use anyhow::Result;
use rivetkit::client::GetOptions;
use rivetkit::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use tartan_telemetry::{Operation, step};

use crate::actors::extension::{Disable, Init as InitExtension, InstallationSpec};
use crate::event_log::append;
use crate::outbox::{Flush, Outbox, SubscriberSource};
use crate::sql::{integer, param_integer, param_optional_text, param_text, text};
use crate::{
    EventPattern, PackageInfo, PackageQuery, SubscribeInstallation, extension_handle, forge_handle,
};

/// The operation of installing, upgrading, configuring or removing one extension.
const INSTALL: &str = "extension.install";

/// The span of changing one installation.
fn install_span(target: &InstallTarget, extension_id: &str, change: &str) -> tracing::Span {
    tracing::info_span!(
        "extension.install",
        extension_id,
        change,
        repo_id = %target.repo_id,
        project = target.scope(),
        outcome = tracing::field::Empty,
        otel.status_code = tracing::field::Empty,
        error.message = tracing::field::Empty,
    )
}

/// The installations table. A removed installation keeps its row (disabled), so configuring it
/// again finds its id and its data. `project` is the name of the project the installation is
/// on, `''` for the repository's own.
pub(crate) const INSTALLATIONS_SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS installations (
        project TEXT NOT NULL DEFAULT '',
        extension_id TEXT NOT NULL,
        installation_id TEXT NOT NULL UNIQUE,
        version TEXT NOT NULL,
        digest TEXT NOT NULL,
        config TEXT NOT NULL,
        enabled INTEGER NOT NULL DEFAULT 0,
        PRIMARY KEY (project, extension_id)
    );
";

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
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ProjectRef {
    /// Its name.
    pub name: String,
    /// Its directory, relative to the repository root.
    pub root: String,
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

/// The repository, or the project of it, installations are made on.
pub(crate) struct InstallTarget {
    /// The group the repository belongs to.
    pub(crate) parent_id: String,
    /// The repository.
    pub(crate) repo_id: String,
    /// The repository's path.
    pub(crate) path: String,
    /// The project, or `None` for the repository's own installations.
    pub(crate) project: Option<ProjectRef>,
}

impl InstallTarget {
    fn scope(&self) -> &str {
        self.project.as_ref().map_or("", |p| p.name.as_str())
    }
}

/// Makes the installations match `wanted`, the configuration at commit `sha`.
///
/// The checks come first and are all or nothing: a configuration naming a package that is not
/// in `available` (the deployment's, as `id@version`), or a package whose `requires` it does not
/// also install, is refused, `config.refused` is recorded, and nothing changes. Then each
/// extension is initialised in turn, the extensions a package requires before it. If one
/// fails, the installations already changed stay changed, nothing is recorded, and the error is
/// returned: the repository actor applies the same configuration again later, and the
/// extensions already initialised are then unchanged, so the repository converges on the
/// configuration. Once every extension is initialised, `config.applied` is recorded in
/// `source`'s log, in the transaction that also stores the configuration's signing rule as the
/// rule in force (`signing_rule`; no rule deletes the row) and `sha` as the applied commit.
/// `signing_rule.config_commit` becomes `sha` only when the rule changes. Returns whether the
/// configuration was applied.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn reconcile<A>(
    ctx: &Ctx<A>,
    outbox: &Arc<Outbox>,
    source: &str,
    target: &InstallTarget,
    sha: &str,
    wanted: BTreeMap<String, Wanted>,
    available: &BTreeSet<String>,
    signing: Option<&tartan_config::signing::SigningRule>,
    private: bool,
    image: Option<&str>,
    mirrors: &BTreeMap<String, tartan_config::mirrors::Mirror>,
) -> Result<bool>
where
    A: Actor + Handler<Flush>,
{
    let client = ctx.client()?;
    let forge = forge_handle(&client)?;
    let mut packages: BTreeMap<String, PackageInfo> = BTreeMap::new();
    let mut problems = Vec::new();
    for (extension_id, want) in &wanted {
        let package_name = format!("{extension_id}@{}", want.version);
        if !available.contains(&package_name) {
            problems.push(format!(
                "{package_name} is not available: no module the deployment lists holds it"
            ));
            continue;
        }
        let found = forge
            .send(PackageQuery {
                id: extension_id.clone(),
                version: want.version.clone(),
            })
            .await?;
        match found {
            None => problems.push(format!("{package_name} is not registered")),
            Some(package) => {
                problems.extend(missing_requirements(&package, &wanted));
                packages.insert(extension_id.clone(), package);
            }
        }
    }
    if !problems.is_empty() {
        refuse(ctx, outbox, source, sha, target.scope(), problems).await?;
        return Ok(false);
    }
    let scope = target.scope().to_owned();

    let pool = ctx.inner().client_pool_name().map(str::to_owned);
    let project_name = target.project.as_ref().map(|p| p.name.clone());
    let mut summary = Vec::new();
    let mut wanted = wanted;
    for extension_id in install_order(&packages) {
        let Some(want) = wanted.remove(&extension_id) else {
            continue;
        };
        let package = &packages[&extension_id];
        let current = row(ctx, &scope, &extension_id).await?;
        let config = want.config.to_string();
        let installation_id = current
            .as_ref()
            .map(|row| row.info.installation_id.clone())
            .unwrap_or_else(|| ulid::Ulid::new().to_string().to_lowercase());
        let change = match &current {
            None => "installed",
            Some(row) if !row.enabled => "installed",
            Some(row) if row.info.digest != package.digest => "upgraded",
            Some(row) if row.config != config => "configured",
            Some(_) => continue,
        };
        let init = InitExtension {
            spec: InstallationSpec {
                installation_id: installation_id.clone(),
                extension_id: extension_id.clone(),
                version: package.version.clone(),
                digest: package.digest.clone(),
                config: config.clone(),
                parent_id: target.parent_id.clone(),
                repo_id: target.repo_id.clone(),
                path: target.path.clone(),
                project: target.project.clone(),
            },
        };
        let subscribe = SubscribeInstallation {
            installation_id: installation_id.clone(),
            patterns: subscriptions(&package.manifest)?,
            repo_id: target.repo_id.clone(),
            pool: pool.clone(),
            project: scope.clone(),
        };
        let extension = extension_handle(&client, &installation_id, pool.clone())?;
        // Persist the installation row and its `extension.<change>` event atomically in one
        // transaction so a failure on a subsequent extension never loses this event.
        let (scope_tx, ext_tx, inst_tx, ver_tx, dig_tx, cfg_tx, src_tx, sha_tx, proj_tx) = (
            scope.clone(),
            extension_id.clone(),
            installation_id.clone(),
            package.version.clone(),
            package.digest.clone(),
            config,
            source.to_owned(),
            sha.to_owned(),
            project_name.clone(),
        );
        let record = crate::sql::run_tx(ctx.sql(), "install_extension", move |tx| async move {
            tx.execute(
                "INSERT INTO installations
                 (project, extension_id, installation_id, version, digest, config, enabled)
                 VALUES (?, ?, ?, ?, ?, ?, 1)
                 ON CONFLICT (project, extension_id) DO UPDATE SET version = excluded.version,
                   digest = excluded.digest, config = excluded.config, enabled = 1",
                Some(vec![
                    param_text(scope_tx.as_str()),
                    param_text(ext_tx.as_str()),
                    param_text(inst_tx.as_str()),
                    param_text(ver_tx.as_str()),
                    param_text(dig_tx.as_str()),
                    param_text(cfg_tx.as_str()),
                ]),
            )
            .await?;
            let mut data = json!({
                "extension_id": ext_tx,
                "installation_id": inst_tx,
                "version": ver_tx,
                "sha": sha_tx,
            });
            if let Some(project) = &proj_tx {
                data["project"] = json!(project);
            }
            append(&tx, &src_tx, &format!("extension.{change}"), data).await?;
            Ok(())
        });
        Operation::new(INSTALL, install_span(target, &extension_id, change))
            .with("extension_id", extension_id.as_str())
            .with("change", change)
            .run(async {
                step(INSTALL, "init", extension.send(init)).await?;
                step(INSTALL, "subscribe", forge.send(subscribe)).await?;
                step(INSTALL, "record", record).await
            })
            .await?;
        summary.push(json!({ "extension_id": extension_id, "change": change }));
    }

    for row in enabled_rows(ctx, Some(&scope)).await? {
        if packages.contains_key(&row.info.extension_id) {
            continue;
        }
        let extension = client.get_typed::<crate::Extension>(
            crate::actors::EXTENSION,
            [row.info.installation_id.as_str()],
            GetOptions::default(),
        )?;
        let unsubscribe = SubscribeInstallation {
            installation_id: row.info.installation_id.clone(),
            patterns: Vec::new(),
            repo_id: target.repo_id.clone(),
            pool: pool.clone(),
            project: scope.clone(),
        };
        let (scope_tx, ext_tx, inst_tx, ver_tx, src_tx, sha_tx, proj_tx) = (
            scope.clone(),
            row.info.extension_id.clone(),
            row.info.installation_id.clone(),
            row.info.version.clone(),
            source.to_owned(),
            sha.to_owned(),
            project_name.clone(),
        );
        let record = crate::sql::run_tx(ctx.sql(), "uninstall_extension", move |tx| async move {
            tx.execute(
                "UPDATE installations SET enabled = 0 WHERE project = ? AND extension_id = ?",
                Some(vec![
                    param_text(scope_tx.as_str()),
                    param_text(ext_tx.as_str()),
                ]),
            )
            .await?;
            let mut data = json!({
                "extension_id": ext_tx,
                "installation_id": inst_tx,
                "version": ver_tx,
                "sha": sha_tx,
            });
            if let Some(project) = &proj_tx {
                data["project"] = json!(project);
            }
            append(&tx, &src_tx, "extension.uninstalled", data).await?;
            Ok(())
        });
        let span = install_span(target, &row.info.extension_id, "uninstalled");
        Operation::new(INSTALL, span)
            .with("extension_id", row.info.extension_id.as_str())
            .with("change", "uninstalled")
            .run(async {
                step(INSTALL, "disable", extension.send(Disable {})).await?;
                step(INSTALL, "unsubscribe", forge.send(unsubscribe)).await?;
                step(INSTALL, "record", record).await
            })
            .await?;
        summary.push(json!({ "extension_id": row.info.extension_id, "change": "uninstalled" }));
    }

    let source = source.to_owned();
    let sha = sha.to_owned();
    let rule = signing.map(|rule| rule.to_json());
    let image = image.map(str::to_owned);
    let mirrors = serde_json::to_string(mirrors)?;
    // A project's configuration has no signing rule and is not the repository's applied one.
    let repository = target.project.is_none();
    let project = project_name;
    crate::sql::run_tx(ctx.sql(), "config_applied", move |tx| async move {
        if repository {
            // Apply visibility atomically with the accepted repository config.
            tx.execute(
                "INSERT OR REPLACE INTO repo_visibility (id, private) VALUES (1, ?)",
                Some(vec![param_integer(i64::from(private))]),
            )
            .await?;
            tx.execute(
                "INSERT OR REPLACE INTO repo_image (id, url, sha) VALUES (1, ?, ?)",
                Some(vec![param_optional_text(image), param_text(sha.as_str())]),
            )
            .await?;
            tx.execute(
                "INSERT OR REPLACE INTO repo_mirrors (id, mirrors) VALUES (1, ?)",
                Some(vec![param_text(mirrors.as_str())]),
            )
            .await?;
            match &rule {
                Some(rule) => {
                    tx.execute(
                        "INSERT INTO signing_rule (id, rule, config_commit) VALUES (1, ?, ?)
                         ON CONFLICT (id) DO UPDATE SET
                           config_commit = CASE WHEN signing_rule.rule = excluded.rule
                             THEN signing_rule.config_commit ELSE excluded.config_commit END,
                           rule = excluded.rule",
                        Some(vec![param_text(rule.as_str()), param_text(sha.as_str())]),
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
                Some(vec![param_text(sha.as_str())]),
            )
            .await?;
        }
        let mut data = json!({ "sha": sha, "changes": summary });
        if let Some(project) = &project {
            data["project"] = json!(project);
        }
        append(&tx, &source, "config.applied", data).await?;
        Ok(())
    })
    .await?;
    outbox.flush_later(ctx, SubscriberSource::Forge);
    Ok(true)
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

/// The event patterns a manifest subscribes to.
fn subscriptions(manifest: &Value) -> Result<Vec<EventPattern>> {
    Ok(manifest["subscribe"]
        .as_array()
        .map(|entries| {
            entries
                .iter()
                .filter_map(|entry| entry["event"].as_str())
                .map(str::parse::<EventPattern>)
                .collect::<Result<Vec<_>, _>>()
        })
        .transpose()?
        .unwrap_or_default())
}

struct Row {
    info: InstallationInfo,
    config: String,
    enabled: bool,
}

fn row_from(row: &[rivetkit::ColumnValue]) -> Result<Row> {
    Ok(Row {
        info: InstallationInfo {
            extension_id: text(row, 0)?,
            installation_id: text(row, 1)?,
            version: text(row, 2)?,
            digest: text(row, 3)?,
            project: text(row, 6)?,
        },
        config: text(row, 4)?,
        enabled: integer(row, 5)? != 0,
    })
}

const ROW_COLUMNS: &str =
    "extension_id, installation_id, version, digest, config, enabled, project";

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

/// The projects that have installations, enabled or not.
pub(crate) async fn scopes<A: Actor>(ctx: &Ctx<A>) -> Result<BTreeSet<String>> {
    let result = ctx
        .sql()
        .query(
            "SELECT DISTINCT project FROM installations WHERE project != ''",
            None,
        )
        .await?;
    result.rows.iter().map(|r| text(r, 0)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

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
