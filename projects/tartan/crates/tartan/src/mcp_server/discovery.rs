//! Read-only discovery. Cursors identify an already-visible result. They
//! grant no rights, and every page is filtered for the current caller.

use std::collections::{BTreeMap, HashSet};

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use futures_util::{StreamExt, TryStreamExt, stream};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use tartan_forge::{ListChildren, NodeInfo, NodeKind, NodePath, ProjectInfo, group_handle};

use super::{
    ApiError, ERR_INVALID_REQUEST, GatewayBackend, McpBackend, Operation, check_allowed_keys,
    optional_string, resolve_read_repo, tool_fail, tool_result,
};

const DEFAULT_LIMIT: usize = 25;
const MAX_LIMIT: usize = 100;
const PARALLEL_READS: usize = 8;

// Traverse each group once. Group counts and cached read decisions cannot
// be used here: the caller may see only a subset of the descendants.
pub(super) async fn visible_nodes(backend: &GatewayBackend<'_>) -> Result<Vec<NodeInfo>, ApiError> {
    let state = backend.state;
    let principal = &backend.session.principal;
    let mut pending = vec![(state.tree.root_id(&state.client).await?, None)];
    let mut groups = Vec::new();
    let mut repos = Vec::new();
    while let Some((id, pool)) = pending.pop() {
        let children = group_handle(&state.client, &id, pool)?
            .send(ListChildren {})
            .await?;
        for node in children {
            match node.kind {
                NodeKind::Group => {
                    pending.push((node.id.clone(), node.pool.clone()));
                    groups.push(node);
                }
                NodeKind::Repo => repos.push(node),
            }
        }
    }
    let checked: Vec<_> = stream::iter(repos)
        .map(|repo| async move {
            let readable = crate::repo_rights::in_repo(state, principal, &repo)
                .await?
                .is_some();
            Ok::<_, ApiError>((repo, readable))
        })
        .buffered(PARALLEL_READS)
        .try_collect()
        .await?;
    Ok(filter_groups(groups, checked))
}

// As in the tree API, an authenticated caller can see a genuinely empty
// group, but not one whose only repositories are hidden from them.
fn filter_groups(groups: Vec<NodeInfo>, repos: Vec<(NodeInfo, bool)>) -> Vec<NodeInfo> {
    let mut occupied = HashSet::<NodePath>::new();
    let mut visible = HashSet::<NodePath>::new();
    let mut result = Vec::new();
    for (repo, readable) in repos {
        for path in std::iter::successors(repo.path.parent(), NodePath::parent) {
            occupied.insert(path.clone());
            if readable {
                visible.insert(path);
            }
        }
        if readable {
            result.push(repo);
        }
    }
    result.extend(groups.into_iter().filter(|node| {
        // An empty subgroup cannot reveal a hidden ancestor's path.
        std::iter::successors(Some(node.path.clone()), NodePath::parent)
            .all(|path| !occupied.contains(&path) || visible.contains(&path))
    }));
    result
}

// The server or the bearer grant can restrict a session. Do not walk the
// forge at all in that case. resolve_repo also checks the bound actor id.
async fn nodes(backend: &dyn McpBackend) -> Result<Vec<NodeInfo>, ApiError> {
    if let Some(path) = backend.repo_restriction() {
        return match backend.resolve_repo(path).await {
            Ok(repo) => Ok(vec![repo]),
            Err(ApiError::Forbidden(_) | ApiError::NotFound(_)) => Ok(Vec::new()),
            Err(err) => Err(err),
        };
    }
    backend.visible_nodes().await
}

#[derive(Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord, Clone)]
struct Key(u8, String, String);

struct Page {
    needle: String,
    after: Option<Key>,
    limit: usize,
    found: BTreeMap<Key, Value>,
}

impl Page {
    fn parse(args: &Map<String, Value>) -> Result<Self, ()> {
        let query = optional_string(args, "query")?.unwrap_or_default().trim();
        if query.chars().count() > 200 {
            return Err(());
        }
        let limit = match args.get("limit") {
            Some(v) => usize::try_from(v.as_u64().ok_or(())?).map_err(|_| ())?,
            None => DEFAULT_LIMIT,
        };
        if !(1..=MAX_LIMIT).contains(&limit) {
            return Err(());
        }
        let after = match optional_string(args, "cursor")? {
            None => None,
            Some(cursor) if cursor.len() <= 4096 => {
                let data = URL_SAFE_NO_PAD.decode(cursor).map_err(|_| ())?;
                Some(serde_json::from_slice::<Key>(&data).map_err(|_| ())?)
            }
            Some(_) => return Err(()),
        };
        Ok(Self {
            needle: query.to_lowercase(),
            after,
            limit,
            found: BTreeMap::new(),
        })
    }

    fn rank(&self, name: &str, others: &[&str]) -> Option<u8> {
        let name = name.to_lowercase();
        if self.needle.is_empty() || self.needle == name {
            Some(0)
        } else if others.iter().any(|s| s.to_lowercase() == self.needle) {
            Some(1)
        } else if name.contains(&self.needle)
            || others
                .iter()
                .any(|s| s.to_lowercase().contains(&self.needle))
        {
            Some(2)
        } else {
            None
        }
    }

    // Retain one extra visible result only. The cursor never contains a count
    // or the path of a repository skipped by an access check.
    fn push(&mut self, key: Key, value: impl FnOnce() -> Value) {
        if self.after.as_ref().is_some_and(|start| start >= &key) {
            return;
        }
        if self.found.len() > self.limit
            && self
                .found
                .last_key_value()
                .is_some_and(|(last, _)| last <= &key)
        {
            return;
        }
        self.found.insert(key, value());
        if self.found.len() > self.limit + 1 {
            self.found.pop_last();
        }
    }

    fn finish(mut self, field: &str) -> Value {
        let mut out = Map::new();
        if self.found.len() > self.limit {
            self.found.pop_last();
            if let Some((last, _)) = self.found.last_key_value()
                && let Ok(bytes) = serde_json::to_vec(last)
            {
                out.insert("nextCursor".into(), json!(URL_SAFE_NO_PAD.encode(bytes)));
            }
        }
        out.insert(
            field.into(),
            Value::Array(self.found.into_values().collect()),
        );
        tool_result(Value::Object(out), false)
    }
}

pub(super) async fn repositories(backend: &dyn McpBackend, args: Map<String, Value>) -> Value {
    if !check_allowed_keys(&args, &["query", "limit", "cursor"]) {
        return tool_fail(ERR_INVALID_REQUEST);
    }
    let Ok(mut page) = Page::parse(&args) else {
        return tool_fail(ERR_INVALID_REQUEST);
    };
    let found = match nodes(backend).await {
        Ok(nodes) => nodes,
        Err(err) => return tool_fail(Operation::Request.message(&err)),
    };
    for node in found {
        let path = node.path.to_string();
        let Some(slug) = node.slug() else { continue };
        let Some(rank) = page.rank(slug.as_str(), &[&path]) else {
            continue;
        };
        page.push(Key(rank, path.clone(), String::new()), || {
            let mut item = json!({"kind":node.kind, "name":slug.as_str(), "path":path, "url":format!("{}/{path}", backend.origin())});
            if node.kind == NodeKind::Repo {
                item["repository"] = json!(path);
            }
            item
        });
    }
    page.finish("nodes")
}

fn project_value(origin: &str, repository: &str, project: ProjectInfo, scoped: bool) -> Value {
    let url = format!("{origin}/{repository}/-/p/{}", project.name);
    let extensions = project
        .installations
        .into_iter()
        .map(|i| i.extension_id)
        .collect::<Vec<_>>();
    let mut item = json!({"repository":repository, "name":project.name,
        "root":project.root, "sha":project.sha, "extensions":extensions, "url":url});
    if let Some(name) = project.display_name {
        item["displayName"] = json!(name);
    }
    if let Some(group) = project.group {
        item["group"] = json!(group);
    }
    if scoped {
        item["open_issues"] = json!(project.open_issues);
    }
    item
}

pub(super) async fn projects(backend: &dyn McpBackend, args: Map<String, Value>) -> Value {
    if !check_allowed_keys(&args, &["repository", "query", "limit", "cursor"]) {
        return tool_fail(ERR_INVALID_REQUEST);
    }
    let Ok(mut page) = Page::parse(&args) else {
        return tool_fail(ERR_INVALID_REQUEST);
    };
    let scoped = args.contains_key("repository");
    let repos = if scoped {
        let Some(raw) = args.get("repository").and_then(Value::as_str) else {
            return tool_fail(ERR_INVALID_REQUEST);
        };
        let repo = match resolve_read_repo(backend, raw).await {
            Ok(repo) => repo,
            Err(err) => return err,
        };
        vec![repo]
    } else {
        match nodes(backend).await {
            Ok(nodes) => nodes,
            Err(err) => return tool_fail(Operation::Request.message(&err)),
        }
    };
    // Keep the original, complete one-repository response for clients
    // that do not request pagination.
    let legacy = scoped && !args.contains_key("limit") && !args.contains_key("cursor");
    let mut original = Vec::new();
    let mut reads = stream::iter(repos.into_iter().filter(|n| n.kind == NodeKind::Repo))
        .map(|repo| async move {
            let projects = backend.list_projects(&repo).await;
            (repo.path.to_string(), projects)
        })
        .buffered(PARALLEL_READS);
    while let Some((repo, projects)) = reads.next().await {
        let projects = match projects {
            Ok(projects) => projects,
            Err(ApiError::Forbidden(_) | ApiError::NotFound(_)) if !scoped => continue,
            Err(err) => return tool_fail(Operation::Request.message(&err)),
        };
        for project in projects {
            let path = format!("{repo}/-/p/{}", project.name);
            let Some(rank) = page.rank(
                &project.name,
                &[
                    project.display_name.as_deref().unwrap_or_default(),
                    project.group.as_deref().unwrap_or_default(),
                    &project.root,
                    if scoped { "" } else { &path },
                    if scoped { "" } else { &repo },
                ],
            ) else {
                continue;
            };
            let key = Key(rank, repo.clone(), project.name.clone());
            let value = || project_value(backend.origin(), &repo, project, scoped);
            if legacy {
                original.push(value());
            } else {
                page.push(key, value);
            }
        }
    }
    if legacy {
        tool_result(json!({"projects":original}), false)
    } else {
        page.finish("projects")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(path: &str, kind: NodeKind) -> NodeInfo {
        NodeInfo {
            id: path.into(),
            kind,
            path: path.parse().expect("path"),
            parent_id: String::new(),
            pool: None,
            clone_url: None,
            git_location: None,
            open_issues: 99,
        }
    }

    #[test]
    fn private_groups_remain_hidden_and_mixed_groups_reveal_no_descendant_counts() {
        let groups = [
            "org",
            "org/team",
            "org/team/hidden",
            "org/team/hidden/empty",
            "org/empty",
            "other",
            "other/empty",
        ]
        .map(|p| node(p, NodeKind::Group))
        .to_vec();
        let repos = vec![
            (node("org/team/public", NodeKind::Repo), true),
            (node("org/team/hidden/private", NodeKind::Repo), false),
            (node("other/secret", NodeKind::Repo), false),
        ];
        let visible = filter_groups(groups, repos);
        let mut paths: Vec<_> = visible.iter().map(|n| n.path.to_string()).collect();
        paths.sort();
        assert_eq!(paths, ["org", "org/empty", "org/team", "org/team/public"]);
    }

    #[test]
    fn pagination_retains_only_the_best_visible_keys_plus_a_lookahead() {
        let mut page = Page::parse(&Map::from_iter([("limit".into(), json!(2))])).expect("page");
        for index in (0..200).rev() {
            page.push(Key(0, format!("repo-{index:03}"), "name".into()), || {
                json!(index)
            });
            assert!(page.found.len() <= 3);
        }
        let result = page.finish("projects");
        assert_eq!(result["structuredContent"]["projects"], json!([0, 1]));
        assert!(result["structuredContent"]["nextCursor"].is_string());
    }
}
