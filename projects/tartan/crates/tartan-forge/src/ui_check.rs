//! The host's check of extension UI: `tartan-ui@2` documents from `render` and action results
//! from `on-action` (spec: extension-contributions). The node vocabulary is
//! `sdk/tartan-ui.schema.json`; the host enforces what the web relies on:
//!
//! - at most [`MAX_NODES`] nodes, [`MAX_BYTES`] bytes and [`MAX_DEPTH`] levels of nodes;
//! - only the schema's node types, so no HTML: there is no node for it, and keys that would
//!   carry it (`html`, `innerHTML`, `dangerouslySetInnerHTML`) are refused anywhere;
//! - links (`href`, `rowHref`) are http(s) URLs, forge paths or relative paths, and an action
//!   result's `navigate` a forge path or a relative path;
//!   `javascript:`, `data:` and every other scheme are refused;
//! - tones are the frozen six, also as the values of a `tones` map; icons (`icon`, the values
//!   of an `icons` map) are names of the web's icon set, `[a-z0-9-]{1,32}`;
//! - intents (`action`, `onMove`, `onChange`, `onSave`) name actions the manifest declares,
//!   and `query` nodes name the extension's own read tools;
//! - an action result's `invalidate` names the extension's pages and slot contributions.
//!
//! A `person` node is `{"t": "person", "account": …}` or `{"t": "person", "did": …}`. The web UI
//! resolves it to a handle or name with `GET /-/api/people`, so the host refuses a document whose
//! `person` node does not name exactly one account id or DID Tartan accepts, rather than pass an
//! arbitrary string to the people lookup (design D14 of atproto-identity).
//!
//! The SDK and `types.#DID` accept `did:web:localhost` DIDs (with a port) in every build, since
//! development forges use them, while a production forge does not resolve them. Data stored
//! with such a DID (an assignee, say) is still rendered: the host turns its `person` node into
//! a plain `text` node showing the DID, so one value cannot fail a whole view.

use serde_json::{Map, Value};
use tartan_atproto::Mode;
use tartan_atproto::did::Did;
use tartan_extensions::Contributes;

/// The most nodes a document may hold.
pub const MAX_NODES: usize = 500;
/// The largest document, serialized.
pub const MAX_BYTES: usize = 64 * 1024;
/// The deepest nesting of nodes.
pub const MAX_DEPTH: usize = 16;
/// How deep the walk goes through any JSON, nodes or not, before it gives up.
const MAX_JSON_DEPTH: usize = 64;

/// The node types of `tartan-ui@2`, as `sdk/tartan-ui.schema.json` defines them.
pub const NODE_TYPES: &[&str] = &[
    "stack",
    "row",
    "grid",
    "card",
    "section",
    "divider",
    "heading",
    "text",
    "label",
    "badge",
    "empty",
    "markdown",
    "code",
    "link",
    "person",
    "stat",
    "kv",
    "alert",
    "table",
    "list",
    "button",
    "form",
    "input",
    "textarea",
    "select",
    "checkbox",
    "board",
    "markdownLibrary",
    "propertyEditor",
    "markdownEditor",
    "diff",
    "query",
    "timeline",
    "filterBar",
    "nav",
    "split",
    "compose",
    "decisionLog",
    "accessChanges",
    "specReview",
    "reviewDraft",
];

/// The tones, frozen.
pub const TONES: &[&str] = &["neutral", "info", "success", "warning", "danger", "muted"];

/// Keys that bind an intent to a declared action.
const INTENT_KEYS: &[&str] = &[
    "action", "onMove", "onChange", "onSave", "comment", "decide",
];

/// Keys whose value would be markup.
const HTML_KEYS: &[&str] = &["html", "innerHTML", "dangerouslySetInnerHTML"];

/// Checks a `render` result, a `tartan-ui@2` document, against `contributes` (the
/// extension's manifest), turning a localhost `did:web` person node that `mode` does not
/// accept into a `text` node. The error names the first problem.
pub fn check_document(
    doc: &mut Value,
    mode: Mode,
    contributes: &Contributes,
) -> Result<(), String> {
    let size = doc.to_string().len();
    if size > MAX_BYTES {
        return Err(format!("the document is {size} bytes, over {MAX_BYTES}"));
    }
    let mut walker = Walker {
        mode,
        contributes: Some(contributes),
        nodes: 0,
    };
    walker.document(doc)
}

/// Checks an `on-action` result: `{v: 2, toast?, navigate?, render?, invalidate?}`.
pub fn check_action_result(
    result: &mut Value,
    mode: Mode,
    contributes: &Contributes,
) -> Result<(), String> {
    let size = result.to_string().len();
    if size > MAX_BYTES {
        return Err(format!(
            "the action result is {size} bytes, over {MAX_BYTES}"
        ));
    }
    let map = result
        .as_object_mut()
        .ok_or_else(|| "an action result is an object".to_owned())?;
    if map.get("v") != Some(&Value::from(2)) {
        return Err("an action result has v: 2".to_owned());
    }
    for key in map.keys() {
        if !matches!(
            key.as_str(),
            "v" | "toast" | "navigate" | "render" | "invalidate"
        ) {
            return Err(format!("an action result has no {key:?}"));
        }
    }
    if let Some(toast) = map.get("toast") {
        let tone = toast
            .get("tone")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if !TONES.contains(&tone) || !toast.get("text").is_some_and(Value::is_string) {
            return Err("a toast is {tone, text} with one of the six tones".to_owned());
        }
    }
    if let Some(navigate) = map.get("navigate") {
        let path = navigate.as_str().unwrap_or_default();
        let lower = path.to_ascii_lowercase();
        if !safe_link(path) || lower.starts_with("http://") || lower.starts_with("https://") {
            return Err(format!(
                "navigate {navigate} is not a forge path or a relative path"
            ));
        }
    }
    if let Some(invalidate) = map.get("invalidate") {
        let ids = invalidate
            .as_array()
            .ok_or_else(|| "invalidate is a list of contribution ids".to_owned())?;
        for id in ids {
            let id = id.as_str().unwrap_or_default();
            if !contributes.contribution_ids().any(|known| known == id) {
                return Err(format!(
                    "invalidate names {id:?}, which is not one of the extension's pages or slot contributions"
                ));
            }
        }
    }
    if let Some(doc) = map.get_mut("render") {
        let mut walker = Walker {
            mode,
            contributes: Some(contributes),
            nodes: 0,
        };
        walker.document(doc)?;
    }
    Ok(())
}

/// Checks every `person` node in `value`, an extension's `render` or `on-action` result,
/// turning a localhost `did:web` node that `mode` does not accept into a `text` node. The error
/// names the first other offending node. Other rules are [`check_document`]'s.
pub fn check_person_nodes(value: &mut Value, mode: Mode) -> Result<(), String> {
    person_walk(value, mode, 0)
}

/// Whether `link` may be followed: an http(s) URL, a forge path (`/…`, not `//…`) or a
/// relative path, without whitespace, control characters or backslashes.
pub fn safe_link(link: &str) -> bool {
    if link.is_empty()
        || link.len() > 2048
        || link
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || c == '\\')
    {
        return false;
    }
    if let Some(rest) = link.strip_prefix('/') {
        return !rest.starts_with('/');
    }
    let lower = link.to_ascii_lowercase();
    if lower.starts_with("https://") || lower.starts_with("http://") {
        return link.len() > link.find("://").unwrap_or(0) + 3;
    }
    // A scheme is letters, digits, `+`, `-` or `.` before the first `:`; a relative path has no
    // `:` before its first `/`, `?` or `#`.
    let head = link.split(['/', '?', '#']).next().unwrap_or_default();
    !head.contains(':')
}

/// The tools the web calls to fill a node of type `t`.
fn named_tools<'a>(t: &str, map: &'a Map<String, Value>) -> Vec<&'a Value> {
    match t {
        "query" | "specReview" => vec![map.get("tool").unwrap_or(&Value::Null)],
        "markdownLibrary" => map
            .get("collections")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|collection| collection.get("proposals"))
            .map(|proposals| &proposals["tool"])
            .collect(),
        _ => Vec::new(),
    }
}

struct Walker<'a> {
    mode: Mode,
    contributes: Option<&'a Contributes>,
    nodes: usize,
}

impl Walker<'_> {
    fn document(&mut self, doc: &mut Value) -> Result<(), String> {
        let map = doc
            .as_object_mut()
            .ok_or_else(|| "a document is an object".to_owned())?;
        if map.get("v") != Some(&Value::from(2)) {
            return Err("a tartan-ui@2 document has v: 2".to_owned());
        }
        for key in map.keys() {
            if !matches!(key.as_str(), "v" | "root" | "refreshOn") {
                return Err(format!("a document has no {key:?}"));
            }
        }
        if let Some(refresh) = map.get("refreshOn") {
            let ok = refresh
                .as_array()
                .is_some_and(|items| items.len() <= 16 && items.iter().all(Value::is_string));
            if !ok {
                return Err("refreshOn is at most 16 event patterns".to_owned());
            }
        }
        let root = map
            .get_mut("root")
            .ok_or_else(|| "a document has a root node".to_owned())?;
        if root.get("t").is_none() {
            return Err("the root is a node".to_owned());
        }
        self.value(root, 0, 0)
    }

    /// Walks any JSON value; `depth` counts nodes, `json_depth` every level.
    fn value(&mut self, value: &mut Value, depth: usize, json_depth: usize) -> Result<(), String> {
        if json_depth > MAX_JSON_DEPTH {
            return Err("the document is nested too deeply".to_owned());
        }
        match value {
            Value::Object(map) => {
                let depth = if map.contains_key("t") {
                    self.node(map, depth)?;
                    if map.get("t").and_then(Value::as_str) == Some("person") {
                        return person_node(value, self.mode);
                    }
                    depth + 1
                } else {
                    depth
                };
                let Value::Object(map) = value else {
                    return Ok(());
                };
                for (key, child) in map.iter_mut() {
                    self.key(key, child)?;
                    self.value(child, depth, json_depth + 1)?;
                }
                Ok(())
            }
            Value::Array(items) => items
                .iter_mut()
                .try_for_each(|item| self.value(item, depth, json_depth + 1)),
            _ => Ok(()),
        }
    }

    fn node(&mut self, map: &Map<String, Value>, depth: usize) -> Result<(), String> {
        let t = map.get("t").and_then(Value::as_str).unwrap_or_default();
        if !NODE_TYPES.contains(&t) {
            return Err(format!("{:?} is not a tartan-ui@2 node", map["t"]));
        }
        self.nodes += 1;
        if self.nodes > MAX_NODES {
            return Err(format!("the document has more than {MAX_NODES} nodes"));
        }
        if depth >= MAX_DEPTH {
            return Err(format!("nodes are nested more than {MAX_DEPTH} deep"));
        }
        if let Some(contributes) = self.contributes {
            for tool in named_tools(t, map) {
                let tool = tool.as_str().unwrap_or_default();
                let readable = contributes
                    .tool(tool)
                    .is_some_and(Contributes::tool_reads_only);
                if !readable {
                    return Err(format!(
                        "a {t} node names tool {tool:?}, which is not one of the extension's read tools"
                    ));
                }
            }
        }
        Ok(())
    }

    fn key(&self, key: &str, value: &Value) -> Result<(), String> {
        if HTML_KEYS.contains(&key) {
            return Err(format!("{key:?}: tartan-ui has no HTML"));
        }
        match key {
            "href" => {
                let link = value.as_str().unwrap_or_default();
                if !safe_link(link) {
                    return Err(format!("link {value} is not an http(s) URL or a path"));
                }
            }
            "rowHref" => {
                let template = value.as_str().unwrap_or_default();
                let ok = !template.is_empty()
                    && template.len() <= 256
                    && !template.contains("//")
                    && template
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"._~/{}-".contains(&b));
                if !ok {
                    return Err(format!("rowHref {value} is not a relative path template"));
                }
            }
            "tone" => {
                if !value.as_str().is_some_and(|tone| TONES.contains(&tone)) {
                    return Err(format!("tone {value} is not one of {TONES:?}"));
                }
            }
            "tones" => {
                let ok = value.as_object().is_some_and(|tones| {
                    tones
                        .values()
                        .all(|tone| tone.as_str().is_some_and(|tone| TONES.contains(&tone)))
                });
                if !ok {
                    return Err(format!("tones {value} maps values to {TONES:?}"));
                }
            }
            "icon" => {
                if !value.as_str().is_some_and(icon_name) {
                    return Err(format!("icon {value} is not an icon name"));
                }
            }
            "icons" => {
                let ok = value
                    .as_object()
                    .is_some_and(|icons| icons.values().all(|i| i.as_str().is_some_and(icon_name)));
                if !ok {
                    return Err(format!("icons {value} maps values to icon names"));
                }
            }
            _ if INTENT_KEYS.contains(&key) && value.is_object() => {
                let id = value.get("id").and_then(Value::as_str).unwrap_or_default();
                if let Some(contributes) = self.contributes
                    && contributes.action(id).is_none()
                {
                    return Err(format!(
                        "{key} names action {id:?}, which the manifest does not declare"
                    ));
                }
            }
            _ => {}
        }
        Ok(())
    }
}

/// Whether `name` names an icon of the web's set, as manifests name them.
fn icon_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 32
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// Whether `did` is a `did:web` DID of `localhost` or a name under it, with or without a port.
fn is_localhost_web(did: &str) -> bool {
    did.strip_prefix("did:web:").is_some_and(|ident| {
        let host = ident.split_once("%3A").map_or(ident, |(host, _)| host);
        host == "localhost" || host.ends_with(".localhost")
    })
}

/// Checks one `person` node, turning a localhost DID `mode` refuses into a `text` node.
fn person_node(value: &mut Value, mode: Mode) -> Result<(), String> {
    let Value::Object(map) = value else {
        return Ok(());
    };
    match (map.get("account"), map.get("did")) {
        (Some(account), None) => {
            let account = account.as_str().unwrap_or_default();
            if !tartan_identity_api::is_account_id(account) {
                return Err(format!(
                    "a person node's account {account:?} is not an account id"
                ));
            }
            return Ok(());
        }
        (Some(_), Some(_)) => {
            return Err("a person node names both an account and a did".to_owned());
        }
        _ => {}
    }
    let did = map
        .get("did")
        .and_then(Value::as_str)
        .ok_or_else(|| "a person node has no account or did".to_owned())?
        .to_owned();
    if let Err(error) = Did::parse(&did, mode) {
        if is_localhost_web(&did) {
            *value = serde_json::json!({"t": "text", "text": did});
            return Ok(());
        }
        return Err(format!("a person node's did {did:?} is invalid: {error}"));
    }
    Ok(())
}

fn person_walk(value: &mut Value, mode: Mode, depth: usize) -> Result<(), String> {
    if depth > MAX_JSON_DEPTH {
        return Err("the document is nested too deeply".to_owned());
    }
    match value {
        Value::Object(map) => {
            if map.get("t").and_then(Value::as_str) == Some("person") {
                return person_node(value, mode);
            }
            map.values_mut()
                .try_for_each(|child| person_walk(child, mode, depth + 1))
        }
        Value::Array(items) => items
            .iter_mut()
            .try_for_each(|item| person_walk(item, mode, depth + 1)),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_valid_did_passes() {
        let doc = json!({"v": 1, "root": {"t": "stack", "children": [
            {"t": "person", "did": "did:plc:ewvi7nxzyoun6zhxrhs64oiz"},
            {"t": "kv", "items": [{"k": "Owner", "v": {"t": "person", "did": "did:web:rawkode.dev"}}]},
        ]}});
        let mut checked = doc.clone();
        assert_eq!(check_person_nodes(&mut checked, Mode::Production), Ok(()));
        assert_eq!(checked, doc);
    }

    #[test]
    fn an_invalid_did_is_refused() {
        for did in [
            json!("admin"),
            json!("did:plc:short"),
            json!("did:web:a.example:path"),
            json!(7),
        ] {
            let mut doc = json!({"v": 1, "root": {"t": "table", "columns": ["Who"],
                "rows": [[{"t": "person", "did": did}]]}});
            assert!(
                check_person_nodes(&mut doc, Mode::Production).is_err(),
                "{did} should be refused"
            );
        }
        let mut missing = json!({"render": {"v": 1, "root": {"t": "person"}}});
        assert!(check_person_nodes(&mut missing, Mode::Production).is_err());
    }

    #[test]
    fn a_localhost_did_is_shown_as_text_outside_development() {
        for did in [
            "did:web:localhost%3A9400",
            "did:web:localhost",
            "did:web:alice.localhost%3A9400",
        ] {
            let mut doc = json!({"v": 1, "root": {"t": "stack", "children": [
                {"t": "person", "did": did},
                {"t": "person", "did": "did:web:rawkode.dev"},
            ]}});
            assert_eq!(check_person_nodes(&mut doc, Mode::Production), Ok(()));
            assert_eq!(
                doc["root"]["children"],
                json!([
                    {"t": "text", "text": did},
                    {"t": "person", "did": "did:web:rawkode.dev"},
                ])
            );
        }
    }

    #[test]
    fn an_account_passes_and_a_bad_one_is_refused() {
        let doc =
            json!({"v": 1, "root": {"t": "person", "account": "acct_01jdzx3v6q8k9m2n4p5r7s8t9w"}});
        let mut checked = doc.clone();
        assert_eq!(check_person_nodes(&mut checked, Mode::Production), Ok(()));
        assert_eq!(checked, doc);
        for node in [
            json!({"t": "person", "account": "admin"}),
            json!({"t": "person", "account": 7}),
            json!({"t": "person", "account": "acct_01jdzx3v6q8k9m2n4p5r7s8t9w",
                   "did": "did:web:rawkode.dev"}),
        ] {
            let mut doc = json!({"v": 1, "root": node});
            assert!(
                check_person_nodes(&mut doc, Mode::Production).is_err(),
                "{node}"
            );
        }
    }

    #[test]
    fn other_nodes_and_text_are_untouched() {
        let mut doc = json!({"v": 1, "root": {"t": "text", "text": "person"}, "person": "admin"});
        assert_eq!(check_person_nodes(&mut doc, Mode::Production), Ok(()));
    }

    fn contributes() -> Contributes {
        Contributes::parse(Some(&json!({
            "pages": [{"id": "board", "route": "", "title": "Board"}],
            "slots": [{"slot": "repo.tab", "id": "boards", "page": "board"}],
            "actions": [{"id": "move"}],
            "tools": [
                {"name": "list", "access": "read"},
                {"name": "move", "access": "write"},
                {"name": "members", "access": "write", "readOnly": true},
            ],
        })))
        .expect("valid")
    }

    fn doc(root: Value) -> Value {
        json!({"v": 2, "root": root})
    }

    fn check(mut value: Value) -> Result<(), String> {
        check_document(&mut value, Mode::Production, &contributes())
    }

    #[test]
    fn a_rich_document_passes() {
        let board = json!({"t": "board", "columns": [{"id": "todo", "title": "To do", "tone": "info"}],
            "cards": [{"id": "1", "column": "todo", "title": "One", "href": "issues/1",
                       "payload": {"number": 1}}],
            "onMove": {"id": "move", "payload": {"board": "b"}}});
        let query = json!({"t": "query", "tool": "list", "items": "issues", "rowHref": "issues/{number}",
            "columns": [{"key": "title", "title": "Title"}]});
        let list = json!({"t": "query", "tool": "list", "items": "issues", "layout": "list",
            "columns": [{"key": "state", "title": "State", "kind": "icon",
                         "tones": {"open": "success", "closed": "muted"},
                         "icons": {"open": "issue-opened", "closed": "issue-closed"}},
                        {"key": "properties", "title": "P", "kind": "chips", "defs": "properties"}]});
        let nav = json!({"t": "nav", "label": "Boards", "items": [
            {"text": "Triage", "href": "triage", "icon": "project", "current": true},
            {"text": "Gateway", "href": "gateway", "note": "crates/gateway"}]});
        let bar = json!({"t": "filterBar", "refresh": true,
            "filters": [{"name": "state", "kind": "select", "options": [{"value": "open", "count": 3}]}],
            "end": [{"t": "link", "text": "New", "href": "new", "icon": "plus", "variant": "primary"}]});
        let links = json!({"t": "row", "children": [
            {"t": "link", "text": "a", "href": "/acme/web"},
            {"t": "link", "text": "b", "href": "https://example.com/x?y#z"},
            {"t": "link", "text": "c", "href": "boards/triage"},
        ]});
        assert_eq!(
            check(doc(
                json!({"t": "stack", "children": [board, query, list, nav, bar, links]})
            )),
            Ok(())
        );
    }

    #[test]
    fn limits_are_enforced() {
        let many: Vec<Value> = (0..MAX_NODES).map(|_| json!({"t": "divider"})).collect();
        assert!(
            check(doc(json!({"t": "stack", "children": many}))).is_err(),
            "too many nodes"
        );
        let mut deep = json!({"t": "text", "text": "x"});
        for _ in 0..MAX_DEPTH {
            deep = json!({"t": "stack", "children": [deep]});
        }
        assert!(check(doc(deep)).is_err(), "too deep");
        let mut shallow = json!({"t": "text", "text": "x"});
        for _ in 0..MAX_DEPTH - 1 {
            shallow = json!({"t": "stack", "children": [shallow]});
        }
        assert_eq!(check(doc(shallow)), Ok(()));
        let big = "x".repeat(MAX_BYTES);
        assert!(
            check(doc(json!({"t": "text", "text": big}))).is_err(),
            "too large"
        );
    }

    #[test]
    fn links_html_and_unknown_nodes_are_refused() {
        for href in [
            "javascript:alert(1)",
            "JavaScript:alert(1)",
            "data:text/html,<b>",
            "vbscript:x",
            "//evil.example/x",
            "/\\evil",
            "https:// spaced",
            "",
        ] {
            let link = doc(json!({"t": "link", "text": "x", "href": href}));
            assert!(check(link).is_err(), "{href:?} should be refused");
        }
        assert!(check(doc(json!({"t": "html", "html": "<script>"}))).is_err());
        assert!(
            check(doc(
                json!({"t": "card", "children": [], "innerHTML": "<b>"})
            ))
            .is_err()
        );
        assert!(check(doc(json!({"t": "badge", "text": "x", "tone": "red"}))).is_err());
        let bad_nav = json!({"t": "nav", "items": [{"text": "x", "href": "javascript:x"}]});
        assert!(check(doc(bad_nav)).is_err(), "a nav link is a link");
        let bad_tones = json!({"t": "query", "tool": "list", "items": "x",
            "columns": [{"key": "a", "title": "A", "tones": {"open": "red"}}]});
        assert!(check(doc(bad_tones)).is_err(), "tones are the six");
        let bad_icon = json!({"t": "link", "text": "x", "href": "x", "icon": "<svg>"});
        assert!(check(doc(bad_icon)).is_err(), "icons are names");
        assert!(
            check(json!({"v": 1, "root": {"t": "text", "text": "x"}})).is_err(),
            "v1"
        );
    }

    #[test]
    fn intents_and_queries_must_be_declared() {
        let undeclared = json!({"t": "button", "text": "Go", "action": {"id": "delete"}});
        assert!(check(doc(undeclared)).is_err());
        let write_tool = json!({"t": "query", "tool": "move", "items": "x",
            "columns": [{"key": "a", "title": "A"}]});
        assert!(check(doc(write_tool)).is_err());
        let members_only = json!({"t": "query", "tool": "members", "items": "x",
            "columns": [{"key": "a", "title": "A"}]});
        assert_eq!(check(doc(members_only)), Ok(()));

        let review = |tool: &str| doc(json!({"t": "specReview", "tool": tool, "args": {}}));
        assert_eq!(check(review("list")), Ok(()));
        assert!(check(review("move")).is_err());
        assert!(check(doc(json!({"t": "specReview"}))).is_err());
        let library = |tool: &str| {
            doc(
                json!({"t": "markdownLibrary", "title": "Specs", "collections": [
                {"label": "Changes", "path": "changes", "index": "proposal.md",
                 "proposals": {"tool": tool, "entity": "pull"}}]}),
            )
        };
        assert_eq!(check(library("list")), Ok(()));
        assert!(check(library("move")).is_err());
    }

    #[test]
    fn action_results_are_checked() {
        let mut ok = json!({"v": 2, "toast": {"tone": "success", "text": "Moved"},
            "invalidate": ["board", "boards"], "navigate": "/acme/web/-/x/boards"});
        assert_eq!(
            check_action_result(&mut ok, Mode::Production, &contributes()),
            Ok(())
        );
        let mut relative = json!({"v": 2, "navigate": "42"});
        assert_eq!(
            check_action_result(&mut relative, Mode::Production, &contributes()),
            Ok(())
        );
        for bad in [
            json!({"v": 2, "invalidate": ["nope"]}),
            json!({"v": 2, "navigate": "https://elsewhere.example"}),
            json!({"v": 2, "navigate": "javascript:x"}),
            json!({"v": 2, "toast": {"tone": "loud", "text": "x"}}),
            json!({"v": 2, "refresh": ["board"]}),
            json!({"v": 2, "render": {"v": 2, "root": {"t": "script"}}}),
            json!({"v": 1}),
        ] {
            let mut bad_result = bad.clone();
            assert!(
                check_action_result(&mut bad_result, Mode::Production, &contributes()).is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn the_node_types_are_the_schemas() {
        let schema: Value =
            serde_json::from_str(include_str!("../../../sdk/tartan-ui.schema.json"))
                .expect("the schema is JSON");
        let mut from_schema: Vec<String> = schema["$defs"]["node"]["oneOf"]
            .as_array()
            .expect("node is a oneOf")
            .iter()
            .filter_map(|r| r["$ref"].as_str())
            .map(|r| r.trim_start_matches("#/$defs/").to_owned())
            .collect();
        from_schema.sort();
        let mut host: Vec<String> = NODE_TYPES.iter().map(|t| (*t).to_owned()).collect();
        host.sort();
        assert_eq!(host, from_schema);
        let tones: Vec<&str> = schema["$defs"]["tone"]["enum"]
            .as_array()
            .expect("tones")
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert_eq!(tones, TONES);
    }

    #[test]
    fn a_person_in_a_document_is_checked() {
        assert!(check(doc(json!({"t": "person", "did": "admin"}))).is_err());
        let mut local = doc(json!({"t": "person", "did": "did:web:localhost%3A9400"}));
        assert_eq!(
            check_document(&mut local, Mode::Production, &contributes()),
            Ok(())
        );
        assert_eq!(local["root"]["t"], "text");
    }
}
