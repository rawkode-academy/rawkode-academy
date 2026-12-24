//! The repository owns this namespace. A reservation outlives both the setting and the
//! installation's presence, so a link cannot be reassigned by renaming or removing a project.
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use anyhow::Result;
use rivetkit::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tartan_config::issues::ID;

use super::installations::{ProjectRef, Wanted};
use super::repo::Repo;
use crate::sql::{optional_text, param_text, text};

pub(super) fn prefix(wanted: &BTreeMap<String, Wanted>) -> Option<&str> {
    wanted.get(ID)?.config.get("prefix")?.as_str()
}

/// Compare all valid first claims before assigning any. The same owner can reclaim an alias.
#[derive(Default)]
pub(super) struct Claims {
    owners: BTreeMap<String, String>,
    pending: BTreeMap<String, BTreeSet<String>>,
}

impl Claims {
    pub(super) async fn load(ctx: &Ctx<Repo>) -> Result<Self> {
        let result = ctx
            .sql()
            .query("SELECT prefix, project FROM issue_prefixes", None)
            .await?;
        let mut claims = Self::default();
        for row in &result.rows {
            claims.owners.insert(text(row, 0)?, text(row, 1)?);
        }
        Ok(claims)
    }

    pub(super) fn add(&mut self, key: &str, project: &str) {
        self.pending
            .entry(key.to_owned())
            .or_default()
            .insert(project.to_owned());
    }

    /// Ok(true) means this transaction must reserve the prefix.
    pub(super) fn check(&self, key: &str, project: &str) -> Result<bool, String> {
        if let Some(owner) = self.owners.get(key) {
            return if owner == project {
                Ok(false)
            } else {
                Err(format!(
                    "settings.prefix {key} belongs to {owner}, so {project} cannot claim it"
                ))
            };
        }
        if let Some(names) = self.pending.get(key)
            && names.len() > 1
        {
            return Err(format!(
                "settings.prefix {key} requested by multiple projects: {}",
                names.iter().cloned().collect::<Vec<_>>().join(", ")
            ));
        }
        Ok(true)
    }
}

/// Add the active prefix to sibling views. Only the affected Issues installation sees its
/// aliases. This enrichment runs on a plan refresh, never on the issue write path.
pub(super) async fn decorate(
    ctx: &Ctx<Repo>,
    project: &mut ProjectRef,
    extension: &str,
) -> Result<()> {
    let result = ctx
        .sql()
        .query(
            "SELECT config ->> '$.prefix' FROM installations
         WHERE project = ? AND extension_id = ? AND enabled = 1",
            Some(vec![param_text(&project.name), param_text(ID)]),
        )
        .await?;
    if let Some(row) = result.rows.first() {
        project.issue_prefix = optional_text(row, 0)?;
        if extension == ID {
            let aliases = ctx
                .sql()
                .query(
                    "SELECT prefix FROM issue_prefixes WHERE project = ? ORDER BY prefix",
                    Some(vec![param_text(&project.name)]),
                )
                .await?;
            project.issue_aliases = aliases
                .rows
                .iter()
                .map(|r| text(r, 0))
                .collect::<Result<_>>()?;
        }
    }
    Ok(())
}

/// Resolve just these canonical prefixes in the selected repository.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct IssueOwners {
    /// Prefixes in this read, without a hyphen or issue number.
    pub prefixes: Vec<String>,
}

impl Action for IssueOwners {
    type Output = BTreeMap<String, String>;
    const NAME: &'static str = "issue_owners";
}

impl Handler<IssueOwners> for Repo {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        query: IssueOwners,
    ) -> Result<BTreeMap<String, String>> {
        let rows = ctx
            .sql()
            .query(
                "SELECT p.prefix,p.project FROM issue_prefixes p
             JOIN installations i ON i.project=p.project AND i.extension_id=? AND i.enabled=1
             WHERE p.prefix IN (SELECT value FROM json_each(?))",
                Some(vec![
                    param_text(ID),
                    param_text(json!(query.prefixes).to_string()),
                ]),
            )
            .await?;
        rows.rows
            .iter()
            .map(|r| Ok((text(r, 0)?, text(r, 1)?)))
            .collect()
    }
}

/// Inline configurations can install an older immutable package. Check its declared
/// interface before accepting a setting that would otherwise be silently ignored.
pub(super) fn supported(config: &Value, manifest: &Value) -> bool {
    let supports_keys = || {
        manifest["contributes"]["tools"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|t| t["name"] == "get" && t["input"]["properties"].get("key").is_some())
    };
    let supports_push = || {
        manifest["subscribe"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|s| s["event"] == "ref.updated" && s["repositoryOnly"] == true)
    };
    (config.get("prefix").is_none() || supports_keys())
        && (config.get("closeFromCommits").is_none() || supports_push())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_claims_do_not_depend_on_directory_order() {
        for order in [["web", "docs"], ["docs", "web"]] {
            let mut claims = Claims::default();
            for name in order {
                claims.add("WEB", name);
            }
            assert!(claims.check("WEB", "web").is_err());
            assert!(claims.check("WEB", "docs").is_err());
            assert_eq!(claims.check("API", "api"), Ok(true));
            claims.owners.insert("WEB".into(), "web".into());
            assert_eq!(claims.check("WEB", "web"), Ok(false));
            assert!(claims.check("WEB", "docs").is_err());
            assert_eq!(Claims::default().check("WEB", "docs"), Ok(true));
        }
    }

    #[test]
    fn old_packages_still_work_without_new_settings() {
        assert!(supported(&json!({}), &json!({})));
        assert!(!supported(&json!({"prefix":"SITE"}), &json!({})));
        assert!(!supported(
            &json!({"closeFromCommits":{"repository":true}}),
            &json!({})
        ));
    }
}
