//! Resolve only the keys the viewer saw. The tree gateway has already applied the
//! destination repository's visibility and token restrictions, including for guests.
use std::collections::{BTreeMap, BTreeSet};

use serde_json::json;
use tartan_config::issues::{ID, key};
use tartan_forge::{CallReply, InstallationQuery, IssueOwners, NodeInfo, repo_handle};

use crate::{ApiError, access::Principal, extension_routes::call_read_tool, gateway::GatewayState};

const BATCH: usize = 20;

fn parse(keys: Option<&str>) -> Result<BTreeMap<&str, (&str, u32)>, ApiError> {
    let mut parsed = BTreeMap::new();
    for (i, k) in keys.unwrap_or_default().split(',').enumerate() {
        if i >= BATCH {
            return Err(ApiError::BadRequest(format!(
                "at most {BATCH} keys per request"
            )));
        }
        let pair = key(k)
            .ok_or_else(|| ApiError::BadRequest("expected issue keys such as WEB-1".into()))?;
        parsed.insert(k, pair);
    }
    Ok(parsed)
}

pub(crate) async fn resolve(
    state: &GatewayState,
    principal: &Principal,
    repo: &NodeInfo,
    keys: Option<&str>,
) -> Result<BTreeMap<String, String>, ApiError> {
    let keys = parse(keys)?;
    let actor = repo_handle(&state.client, &repo.id, repo.pool.clone())?;
    let prefixes = keys
        .values()
        .map(|(p, _)| p.to_string())
        .collect::<BTreeSet<_>>();
    let owners = actor
        .send(IssueOwners {
            prefixes: prefixes.into_iter().collect(),
        })
        .await?;
    let mut links = BTreeMap::new();
    let mut installations = BTreeMap::new();
    for (key, (prefix, n)) in keys {
        let Some(owner) = owners.get(prefix) else {
            continue;
        };
        if !installations.contains_key(owner) {
            let found = actor
                .send(InstallationQuery {
                    project: owner.clone(),
                    extension_id: ID.into(),
                })
                .await?;
            installations.insert(owner.clone(), found);
        }
        let Some(installation) = &installations[owner] else {
            continue;
        };
        // Check through the same tool as the issue detail page. Never return an issue
        // body, a list of project prefixes, or the reason a particular lookup failed.
        let result = call_read_tool(
            state,
            (repo, installation),
            ("get", json!({"number":n})),
            principal.caller(),
        )
        .await;
        if let Ok(CallReply::Ok(data)) = result
            && data["issue"]["number"] == n
        {
            links.insert(
                key.to_owned(),
                format!("/{}/-/p/{owner}/x/{ID}/{n}", repo.path),
            );
        }
    }
    Ok(links)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_whole_keys_only() {
        assert_eq!(parse(Some("WEB-1,API-2,WEB-1")).expect("keys").len(), 2);
        for invalid in [
            None,
            Some(""),
            Some("WEB-1,"),
            Some("org/repo#WEB-1"),
            Some("WEB-01"),
        ] {
            assert!(parse(invalid).is_err());
        }
        let many = vec!["WEB-1"; BATCH + 1].join(",");
        assert!(parse(Some(&many)).is_err());
    }
}
