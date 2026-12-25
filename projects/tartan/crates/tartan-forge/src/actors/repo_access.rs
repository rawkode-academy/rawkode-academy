//! Who else may do what in a repository: the `access` of its applied configuration
//! ([`tartan_config::access`]), and the rule that only somebody who may change it lands a change
//! to it.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use anyhow::Result;
use async_trait::async_trait;
use rivetkit::prelude::*;
use rivetkit::{Handler, SqliteTransaction};
use serde::{Deserialize, Serialize};
use tartan_config::access::{ACCESS_CHANGE, Access, AccessChange, extension_area};
use tartan_config::{ConfigError, ConfigFiles, ConfigSource};
use tartan_extensions::FALLBACK_PERMISSION;

use crate::PackageInfo;
use crate::actors::extension::InstallationSpec;
use crate::actors::installations::Packages;
use crate::actors::repo::{HostSource, Repo};
use crate::actors::signing::CONFIG_BRANCH;
use crate::actors::{CallerSpan, trace_actor_rpc};
use crate::branch_updates::{BranchUpdate, LandingRule};
use crate::clients::existing_repo_handle;
use crate::services::services;
use crate::sql::{param_text, text};

pub(crate) const ACCESS_SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS repo_access (
        id INTEGER PRIMARY KEY CHECK (id = 1),
        access TEXT NOT NULL
    );
";

/// Stores the applied `access`, as JSON.
pub(crate) async fn store(tx: &SqliteTransaction, access: String) -> Result<()> {
    tx.execute(
        "INSERT OR REPLACE INTO repo_access (id, access) VALUES (1, ?)",
        Some(vec![param_text(access)]),
    )
    .await?;
    Ok(())
}

/// The applied `access`; nobody for a repository that never set it.
pub(crate) async fn applied<A: Actor>(ctx: &Ctx<A>) -> Result<Access> {
    let stored = ctx
        .sql()
        .query("SELECT access FROM repo_access WHERE id = 1", None)
        .await?;
    match stored.rows.first() {
        Some(row) => Ok(serde_json::from_str(&text(row, 0)?)?),
        None => Ok(Access::default()),
    }
}

/// The branches that pushes copy to other Git hosts: names, or the start of some followed by
/// `*`.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct MirroredBranches {}

impl Action for MirroredBranches {
    type Output = BTreeSet<String>;

    const NAME: &'static str = "mirroredBranches";
}

impl Handler<MirroredBranches> for Repo {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        _action: MirroredBranches,
    ) -> Result<BTreeSet<String>> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "repo", MirroredBranches::NAME, async move {
            let mut mirrored = BTreeSet::new();
            let installed = ctx
                .sql()
                .query(
                    "SELECT extension_id, version, digest, config FROM installations
                     WHERE enabled = 1 AND project = ''",
                    None,
                )
                .await?;
            for row in &installed.rows {
                let (id, version, digest) = (text(row, 0)?, text(row, 1)?, text(row, 2)?);
                let loaded = services()?.extensions.load(&id, &version, &digest).await?;
                let egress = &loaded.package.manifest.egress;
                if !egress.from.is_empty() {
                    mirrored.extend(egress.branches(&serde_json::from_str(&text(row, 3)?)?));
                }
            }
            Ok(mirrored)
        })
        .await
    }
}

/// Whether `branch`, a short name, is one of `mirrored`.
pub fn is_mirrored(branch: &str, mirrored: &BTreeSet<String>) -> bool {
    mirrored
        .iter()
        .any(|pattern| match pattern.strip_suffix('*') {
            Some(start) => branch.starts_with(start),
            None => pattern == branch,
        })
}

/// Why `access` cannot be applied, if it names permissions that no extension has: those of an
/// extension the repository installs (`installed`) are in its manifest, and of any other in one
/// of the deployment's packages.
pub(crate) async fn problems<A: Actor>(
    ctx: &Ctx<A>,
    access: &Access,
    installed: &BTreeMap<String, PackageInfo>,
    packages: &mut Packages<'_>,
) -> Result<Vec<String>> {
    let mut problems = Vec::new();
    let mut known: BTreeMap<String, Option<BTreeSet<String>>> = BTreeMap::new();
    for (area, name) in access.extension_permissions() {
        if !known.contains_key(&area) {
            let own: Vec<&String> = installed
                .keys()
                .filter(|id| extension_area(id) == area)
                .collect();
            if let [first, second, ..] = own[..] {
                problems.push(format!(
                    "access: {area}.{name} could be a permission of {first} or of {second}: \
                     install only one of them"
                ));
            }
            let has = match own.first() {
                Some(id) => Some(permissions_of(&installed[*id])),
                None => available_permissions(ctx, &area, packages).await?,
            };
            known.insert(area.clone(), has);
        }
        match &known[&area] {
            None => problems.push(format!(
                "access: there is no permission {area}.{name}: the forge has no extension {area}"
            )),
            Some(has) if name != "*" && !has.contains(&name) => {
                let has: Vec<_> = has.iter().map(|name| format!("{area}.{name}")).collect();
                problems.push(format!(
                    "access: there is no permission {area}.{name}, only {}",
                    has.join(", ")
                ));
            }
            Some(_) => {}
        }
    }
    Ok(problems)
}

/// The names in a package's `access`, or the one that every other package has.
fn permissions_of(package: &PackageInfo) -> BTreeSet<String> {
    match package.manifest["access"].as_object() {
        Some(declared) if !declared.is_empty() => declared.keys().cloned().collect(),
        _ => BTreeSet::from([FALLBACK_PERMISSION.to_owned()]),
    }
}

/// The permissions of every package whose area is `area`; `None` without such a package.
async fn available_permissions<A: Actor>(
    ctx: &Ctx<A>,
    area: &str,
    packages: &mut Packages<'_>,
) -> Result<Option<BTreeSet<String>>> {
    let mut found: Option<BTreeSet<String>> = None;
    for package in packages.of_area(ctx, area).await? {
        found
            .get_or_insert_default()
            .extend(permissions_of(&package));
    }
    Ok(found)
}

/// Lets a change to `access` onto the default branch only for somebody who has `access.change`.
pub(crate) struct AccessRule {
    client: rivetkit::client::Client,
    repo_id: String,
}

impl AccessRule {
    /// The rule for `update`, unless whoever asked for it may change `access`, or it does not
    /// concern the branch that the configuration is read from.
    pub(crate) fn for_update(
        client: rivetkit::client::Client,
        spec: &InstallationSpec,
        update: &BranchUpdate,
    ) -> Option<Self> {
        let may = update.rights.iter().any(|right| right == ACCESS_CHANGE);
        (update.target == CONFIG_BRANCH && !may).then(|| Self {
            client,
            repo_id: spec.repo_id.clone(),
        })
    }
}

/// The `access` of the configuration in `files`; `None` when that is not valid, so that the one
/// before stays in force.
async fn read_access(files: Result<ConfigFiles, ConfigError>) -> Result<Option<Access>> {
    let config = match files {
        Ok(files) => tartan_config::evaluate(files).await,
        Err(error) => Err(error),
    };
    match config {
        Ok(config) => Ok(Some(config.access.unwrap_or_default())),
        Err(ConfigError::Invalid(_)) => Ok(None),
        Err(error) => Err(error.into()),
    }
}

#[async_trait]
impl LandingRule for AccessRule {
    async fn refusal(
        &self,
        before: &dyn ConfigSource,
        after: &dyn ConfigSource,
    ) -> Result<Option<String>> {
        let before = tartan_config::load(before, tartan_config::LIMITS).await;
        let after = tartan_config::load(after, tartan_config::LIMITS).await;
        if let (Ok(before), Ok(after)) = (&before, &after)
            && before.digest() == after.digest()
        {
            return Ok(None);
        }
        let Some(after) = read_access(after).await? else {
            return Ok(None);
        };
        let applied = existing_repo_handle(&self.client, &self.repo_id)?
            .send(crate::RepoStatusQuery {})
            .await?
            .access;
        // The branch may hold one that is about to be applied, or that was refused for some
        // other reason: whoever landed it was allowed to.
        if after == applied || read_access(before).await?.as_ref() == Some(&after) {
            return Ok(None);
        }
        Ok(Some(refusal(&applied.changes(&after))))
    }
}

/// What one commit changes about who may do what, compared with another.
#[derive(Clone, Debug, Serialize)]
pub struct AccessDifference {
    /// Whether the configuration of the later commit is valid. While it is not, nothing changes.
    pub valid: bool,
    /// Who gets or loses what.
    pub changes: Vec<AccessChange>,
}

/// What `to` changes about who may do what in the repository `owner/name` of the Git host,
/// compared with `from`. A `from` whose configuration is not valid counts as `applied`.
pub async fn access_difference(
    (owner, name): (&str, &str),
    from: &str,
    to: &str,
    applied: &Access,
) -> Result<AccessDifference> {
    let tree = services()?.git_tree();
    let at = |rev: &str| HostSource {
        tree,
        owner: owner.to_owned(),
        name: name.to_owned(),
        rev: rev.to_owned(),
    };
    let (from, to) = (at(from), at(to));
    let (before, after) = tokio::join!(
        tartan_config::load(&from, tartan_config::LIMITS),
        tartan_config::load(&to, tartan_config::LIMITS),
    );
    if let (Ok(before), Ok(after)) = (&before, &after)
        && before.digest() == after.digest()
    {
        return Ok(AccessDifference {
            valid: true,
            changes: Vec::new(),
        });
    }
    let Some(after) = read_access(after).await? else {
        return Ok(AccessDifference {
            valid: false,
            changes: Vec::new(),
        });
    };
    let before = read_access(before).await?;
    Ok(AccessDifference {
        valid: true,
        changes: before.as_ref().unwrap_or(applied).changes(&after),
    })
}

fn refusal(changes: &[AccessChange]) -> String {
    let who: Vec<_> = changes.iter().map(|change| change.name.as_str()).collect();
    let who = if who.is_empty() {
        String::new()
    } else {
        format!(" ({})", who.join(", "))
    };
    format!(
        "this changes who may do what in the repository{who}: somebody with the permission \
         {ACCESS_CHANGE} has to land it, in the browser"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mirrored_branches_match_names_and_beginnings() {
        let mirrored = BTreeSet::from(["main".to_owned(), "release/*".to_owned()]);
        assert!(is_mirrored("main", &mirrored) && is_mirrored("release/1", &mirrored));
        assert!(!is_mirrored("maint", &mirrored) && !is_mirrored("fix", &mirrored));
        assert!(is_mirrored("fix", &BTreeSet::from(["*".to_owned()])));
        assert!(!is_mirrored("main", &BTreeSet::new()));
    }
}
