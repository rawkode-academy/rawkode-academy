//! Builders for `tartan-ui@2`, whose single source of truth is the JSON
//! Schema `sdk/tartan-ui.schema.json` (this crate's tests check the builders'
//! output against it). A render returns `ui::doc(root).to_string()`.
//!
//! The host checks every document and refuses an invalid one: at most 500
//! nodes, 64 KiB and 16 levels of nodes; only the schema's node types (there
//! is no HTML); links are http(s) URLs, forge paths (`/…`) or paths relative to
//! the extension's base page, never `javascript:` or `data:`; the six tones;
//! intents ([`action`], `onMove`, `onChange`, `onSave`) name actions the
//! manifest declares; a [`query`] names one of the extension's read tools;
//! and a [`person`] names an account id or a DID.

use serde_json::{Map, Value, json};

/// A `tartan-ui@2` node.
pub type Node = Value;

/// Semantic tones, frozen: the web maps each to its palette.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
	Neutral,
	Info,
	Success,
	Warning,
	Danger,
	Muted,
}

impl Tone {
	pub fn as_str(self) -> &'static str {
		match self {
			Tone::Neutral => "neutral",
			Tone::Info => "info",
			Tone::Success => "success",
			Tone::Warning => "warning",
			Tone::Danger => "danger",
			Tone::Muted => "muted",
		}
	}
}

fn node(t: &str, fields: Vec<(&str, Value)>) -> Node {
	let mut map = Map::new();
	map.insert("t".to_string(), Value::String(t.to_string()));
	for (key, value) in fields {
		if !value.is_null() {
			map.insert(key.to_string(), value);
		}
	}
	Value::Object(map)
}

/// A document.
pub fn doc(root: Node) -> Value {
	json!({ "v": 2, "root": root })
}

/// A document the host re-renders when one of the event patterns arrives.
pub fn doc_refreshing(root: Node, refresh_on: &[&str]) -> Value {
	json!({ "v": 2, "root": root, "refreshOn": refresh_on })
}

pub fn stack(children: Vec<Node>) -> Node {
	node("stack", vec![("children", Value::Array(children))])
}

pub fn row(children: Vec<Node>) -> Node {
	node("row", vec![("children", Value::Array(children))])
}

pub fn grid(children: Vec<Node>, cols: u8) -> Node {
	node(
		"grid",
		vec![("children", Value::Array(children)), ("cols", json!(cols))],
	)
}

pub fn card(children: Vec<Node>) -> Node {
	node("card", vec![("children", Value::Array(children))])
}

pub fn section(title: &str, children: Vec<Node>) -> Node {
	node(
		"section",
		vec![("title", json!(title)), ("children", Value::Array(children))],
	)
}

pub fn divider() -> Node {
	node("divider", vec![])
}

/// A heading of level 2, 3 or 4.
pub fn heading(text: &str, level: u8) -> Node {
	node(
		"heading",
		vec![("text", json!(text)), ("level", json!(level.clamp(2, 4)))],
	)
}

/// A heading with muted text beside it (`Triage` · `Lanes by priority`).
pub fn heading_subtitled(text: &str, level: u8, subtitle: &str) -> Node {
	node(
		"heading",
		vec![
			("text", json!(text)),
			("level", json!(level.clamp(2, 4))),
			("subtitle", json!(subtitle)),
		],
	)
}

pub fn text(text: impl Into<String>) -> Node {
	node("text", vec![("text", Value::String(text.into()))])
}

pub fn text_toned(text: impl Into<String>, tone: Tone) -> Node {
	node(
		"text",
		vec![
			("text", Value::String(text.into())),
			("tone", json!(tone.as_str())),
		],
	)
}

/// Monospace text.
pub fn mono(text: impl Into<String>) -> Node {
	node(
		"text",
		vec![("text", Value::String(text.into())), ("mono", json!(true))],
	)
}

pub fn label(text: impl Into<String>) -> Node {
	node("label", vec![("text", Value::String(text.into()))])
}

pub fn badge(text: impl Into<String>, tone: Tone) -> Node {
	node(
		"badge",
		vec![
			("text", Value::String(text.into())),
			("tone", json!(tone.as_str())),
		],
	)
}

/// An empty state, with an optional explanation.
pub fn empty(text: impl Into<String>, body: Option<&str>) -> Node {
	node(
		"empty",
		vec![("text", Value::String(text.into())), ("body", json!(body))],
	)
}

/// Markdown, rendered by the host without raw HTML.
pub fn markdown(md: impl Into<String>) -> Node {
	node("markdown", vec![("md", Value::String(md.into()))])
}

pub fn code(text: impl Into<String>, lang: Option<&str>) -> Node {
	node(
		"code",
		vec![("text", Value::String(text.into())), ("lang", json!(lang))],
	)
}

/// `href`: an http(s) URL, a forge path (`/…`) or a path relative to the
/// extension's base page (`boards/triage`).
pub fn link(text: impl Into<String>, href: impl Into<String>) -> Node {
	node(
		"link",
		vec![
			("text", Value::String(text.into())),
			("href", Value::String(href.into())),
		],
	)
}

/// A link shown as a button (`primary` for the view's main action), with an
/// optional icon of the web's set (`plus`, `issue-opened`).
pub fn link_button(
	text: impl Into<String>,
	href: impl Into<String>,
	icon: Option<&str>,
	primary: bool,
) -> Node {
	node(
		"link",
		vec![
			("text", Value::String(text.into())),
			("href", Value::String(href.into())),
			("icon", json!(icon)),
			("variant", json!(if primary { "primary" } else { "button" })),
		],
	)
}

/// One link of a [`nav`].
pub struct NavItem<'a> {
	pub text: &'a str,
	pub href: String,
	pub icon: Option<&'a str>,
	/// Muted text after the title (a board's project, say).
	pub note: Option<&'a str>,
	pub current: bool,
}

/// Links between the extension's views, shown as pills with the current one
/// marked: a switcher between boards, say.
pub fn nav(label: &str, items: &[NavItem]) -> Node {
	let items: Vec<Value> = items
		.iter()
		.map(|i| {
			node_fields(vec![
				("text", json!(i.text)),
				("href", json!(i.href)),
				("icon", json!(i.icon)),
				("note", json!(i.note)),
				("current", if i.current { json!(true) } else { Value::Null }),
			])
		})
		.collect();
	node(
		"nav",
		vec![("label", json!(label)), ("items", Value::Array(items))],
	)
}

/// A person, by forge account id (`acct_…`) or by DID (`did:plc:…` or
/// `did:web:…`). The web UI shows them by their linked `@handle` or their name,
/// or a shortened id until it is known, with the id in a tooltip. The host
/// refuses a document whose person node names neither.
pub fn person(id: impl Into<String>) -> Node {
	let id = id.into();
	let key = if id.starts_with(crate::account::PREFIX) {
		"account"
	} else {
		"did"
	};
	node("person", vec![(key, Value::String(id))])
}

pub fn stat(label: &str, value: f64) -> Node {
	node("stat", vec![("label", json!(label)), ("value", json!(value))])
}

/// Key/value pairs; a value is text or a node.
pub fn kv(items: Vec<(String, Node)>) -> Node {
	let items: Vec<Value> = items
		.into_iter()
		.map(|(k, v)| json!({ "k": k, "v": v }))
		.collect();
	node("kv", vec![("items", Value::Array(items))])
}

pub fn alert(tone: Tone, title: &str, body: Option<Node>) -> Node {
	node(
		"alert",
		vec![
			("tone", json!(tone.as_str())),
			("title", json!(title)),
			("body", body.unwrap_or(Value::Null)),
		],
	)
}

/// A table; a cell is text, a number or a node.
pub fn table(columns: &[&str], rows: Vec<Vec<Node>>) -> Node {
	let rows: Vec<Value> = rows.into_iter().map(Value::Array).collect();
	node(
		"table",
		vec![("columns", json!(columns)), ("rows", Value::Array(rows))],
	)
}

pub fn list(items: Vec<Node>) -> Node {
	node("list", vec![("items", Value::Array(items))])
}

/// An intent bound to a declared action (`contributes.actions`): `id`
/// matches `[a-z0-9._-]{1,64}`.
pub fn action(id: &str, payload: Option<Value>, confirm: Option<&str>) -> Value {
	let mut map = Map::new();
	map.insert("id".to_string(), json!(id));
	if let Some(payload) = payload {
		map.insert("payload".to_string(), payload);
	}
	if let Some(confirm) = confirm {
		map.insert("confirm".to_string(), json!(confirm));
	}
	Value::Object(map)
}

pub fn button(text: &str, action: Value, tone: Option<Tone>) -> Node {
	node(
		"button",
		vec![
			("text", json!(text)),
			("action", action),
			("tone", json!(tone.map(Tone::as_str))),
		],
	)
}

/// A form. On submit the host posts `submit` (an [`action`]) with the field
/// values by name at the top level of the payload, the action's own payload
/// merged over them: `on_action` reads `payload["title"]`.
pub fn form(fields: Vec<Node>, submit_text: &str, submit: Value) -> Node {
	node(
		"form",
		vec![
			("fields", Value::Array(fields)),
			("submit", json!({ "text": submit_text, "action": submit })),
		],
	)
}

fn field(t: &str, name: &str, label: Option<&str>, required: bool) -> Node {
	node(
		t,
		vec![
			("name", json!(name)),
			("label", json!(label)),
			("required", if required { json!(true) } else { Value::Null }),
		],
	)
}

/// A one-line text field of a [`form`]; `name` matches `[a-z0-9_]{1,32}`.
pub fn input(name: &str, label: Option<&str>, required: bool) -> Node {
	field("input", name, label, required)
}

/// A forge account field. The web resolves a linked handle or DID to an account id
/// before submitting the form. An empty optional field is submitted as an empty string.
pub fn account_input(name: &str, label: Option<&str>, required: bool) -> Node {
	let mut node = input(name, label, required);
	node["inputType"] = json!("account");
	node["placeholder"] = json!("@handle or acct_…");
	node
}

/// A multi-line text field of a [`form`].
pub fn textarea(name: &str, label: Option<&str>, required: bool) -> Node {
	field("textarea", name, label, required)
}

/// A choice among `options` (value, title) in a [`form`].
pub fn select(name: &str, label: Option<&str>, options: &[(&str, &str)], value: Option<&str>) -> Node {
	let options: Vec<Value> = options
		.iter()
		.map(|(value, label)| json!({ "value": value, "label": label }))
		.collect();
	node(
		"select",
		vec![
			("name", json!(name)),
			("label", json!(label)),
			("options", Value::Array(options)),
			("value", json!(value)),
		],
	)
}

/// A yes/no field of a [`form`].
pub fn checkbox(name: &str, label: Option<&str>, value: bool) -> Node {
	node(
		"checkbox",
		vec![
			("name", json!(name)),
			("label", json!(label)),
			("value", json!(value)),
		],
	)
}

/// A directory of document folders. Each opens at its index file when present.
/// A nested directory groups additional Markdown files by subfolder.
#[derive(Default)]
pub struct Collection<'a> {
	pub label: &'a str,
	pub path: &'a str,
	pub index: &'a str,
	pub exclude: Option<&'a str>,
	/// Subdirectory and the Markdown filename in each of its child folders.
	pub nested: Option<(&'a str, &'a str)>,
	pub newest_first: bool,
	/// Also list folders that open branches add, read at each branch's tip.
	pub branches: bool,
	/// Also list folders that proposed commits add, instead of those on open branches: one of
	/// the extension's read tools and the entity kind it lists. The tool answers
	/// `{"items": [{"id", "title", "ref", "sha"}]}`. When it fails, branches are read.
	pub proposals: Option<(&'a str, &'a str)>,
	/// A Markdown checklist in each folder whose done and total items are shown.
	pub progress: Option<&'a str>,
}

/// An index of the level-3 headings under the `section` heading of `file`, across the folders
/// of the collections at the paths in `from`.
pub struct Outline<'a> {
	pub label: &'a str,
	pub file: &'a str,
	pub section: &'a str,
	pub from: &'a [&'a str],
}

pub fn markdown_library(title: &str, collections: &[Collection<'_>]) -> Node {
	markdown_library_with_outline(title, collections, None)
}

/// A [`markdown_library`] with an [`Outline`] view beside its collections.
pub fn markdown_library_with_outline(
	title: &str,
	collections: &[Collection<'_>],
	outline: Option<&Outline<'_>>,
) -> Node {
	let groups = collections
		.iter()
		.map(|c| {
			let mut group = json!({
				"label": c.label, "path": c.path, "index": c.index, "newestFirst": c.newest_first
			});
			if let Some(name) = c.exclude {
				group["exclude"] = json!(name);
			}
			if let Some((path, index)) = c.nested {
				group["nested"] = json!({ "path": path, "index": index });
			}
			if c.branches {
				group["branches"] = json!(true);
			}
			if let Some((tool, entity)) = c.proposals {
				group["proposals"] = json!({ "tool": tool, "entity": entity });
			}
			if let Some(file) = c.progress {
				group["progress"] = json!(file);
			}
			group
		})
		.collect();
	let mut fields = vec![("title", json!(title)), ("collections", Value::Array(groups))];
	if let Some(o) = outline {
		fields.push((
			"outline",
			json!({ "label": o.label, "file": o.file, "section": o.section, "from": o.from }),
		));
	}
	node("markdownLibrary", fields)
}

/// Lists the repository's projects that have the directory `holds` when a [`markdown_library`]
/// finds nothing of its own.
pub fn or_projects(mut library: Node, holds: &str) -> Node {
	library["projects"] = json!(holds);
	library
}

/// The OpenSpec changes that one commit adds or edits, compared with the specifications of
/// another. `tool`, one of the extension's read tools, answers with `args`
/// `{"title", "state", "ref", "base", "head"}`: the two commits and the branch the head is on.
pub fn spec_review(tool: &str, args: Value) -> Node {
	node("specReview", vec![("tool", json!(tool)), ("args", args)])
}

/// The viewer's review of a pull request, for [`review_draft`].
pub struct ReviewDraft<'a> {
	/// What tells it from the drafts of other pull requests.
	pub id: String,
	/// The commit under review: what the viewer wrote about an earlier one is kept, and marked.
	pub sha: &'a str,
	/// The commit they reviewed last, to show what changed since.
	pub since: Option<&'a str>,
	/// What was said before: `{kind: comment|answer, body, path?, headings?, question?, sha, at,
	/// by?, agent?}`.
	pub notes: Vec<Value>,
	/// What both actions get, besides `body` and `notes`.
	pub payload: Value,
	/// Why the viewer can't approve it, if so.
	pub approve: Option<&'a str>,
	/// Why they can't send it back, if so.
	pub send_back: Option<&'a str>,
}

/// A review that is written across the page: a `specReview` on it takes answers and comments,
/// and this gathers and sends them. `comment` gets the payload with `body` and `notes`, and
/// `decide` also `decision`: `approve` or `request_changes`.
pub fn review_draft(draft: &ReviewDraft<'_>) -> Node {
	let on = |id: &str| action(id, Some(draft.payload.clone()), None);
	node(
		"reviewDraft",
		vec![
			("id", json!(draft.id)),
			("sha", json!(draft.sha)),
			("since", json!(draft.since)),
			("notes", json!(draft.notes)),
			("comment", on("comment")),
			("decide", on("decide")),
			("noApprove", json!(draft.approve)),
			("noSendBack", json!(draft.send_back)),
		],
	)
}

/// A board column.
pub struct Column<'a> {
	pub id: &'a str,
	pub title: &'a str,
	pub tone: Option<Tone>,
}

/// A board lane; `header` (a [`person`], say) is shown instead of the title
/// when given.
pub struct Lane<'a> {
	pub id: &'a str,
	pub title: &'a str,
	pub header: Option<Node>,
}

/// A badge of a [`Card`], with an optional icon of the web's set.
pub struct CardBadge {
	pub text: String,
	pub tone: Tone,
	pub icon: Option<String>,
}

/// A board card. `payload` is merged into the board's `onMove` payload when
/// it is moved; cards of a cell are grouped by `group`, in order. `reference`
/// is shown above the title (`#12`); `properties` are values shown as chips,
/// typed and coloured by the board's property definitions. `entity` (kind,
/// id) is what the card stands for: without `href`, the web links it to the
/// page that shows entities of that kind, whichever extension contributes it.
pub struct Card<'a> {
	pub id: String,
	pub column: &'a str,
	pub lane: Option<&'a str>,
	pub group: Option<&'a str>,
	pub title: String,
	pub reference: Option<String>,
	pub href: Option<String>,
	pub entity: Option<(&'a str, String)>,
	pub payload: Option<Value>,
	pub badges: Vec<CardBadge>,
	pub properties: Option<Value>,
}

/// A board: columns × lanes of cards. Dropping a card in another column posts
/// `on_move` with `{…on_move.payload, …card.payload, column}`. `defs` are
/// property definitions (as for [`property_editor`]) that type and colour the
/// cards' `properties`.
pub fn board(
	columns: &[Column],
	lanes: &[Lane],
	cards: Vec<Card>,
	on_move: Option<Value>,
	defs: Vec<Value>,
) -> Node {
	let columns: Vec<Value> = columns
		.iter()
		.map(|c| {
			node_fields(vec![
				("id", json!(c.id)),
				("title", json!(c.title)),
				("tone", json!(c.tone.map(Tone::as_str))),
			])
		})
		.collect();
	let lanes: Vec<Value> = lanes
		.iter()
		.map(|l| {
			node_fields(vec![
				("id", json!(l.id)),
				("title", json!(l.title)),
				("header", l.header.clone().unwrap_or(Value::Null)),
			])
		})
		.collect();
	let cards: Vec<Value> = cards
		.into_iter()
		.map(|c| {
			let badges: Vec<Value> = c
				.badges
				.iter()
				.map(|b| {
					node_fields(vec![
						("text", json!(b.text)),
						("tone", json!(b.tone.as_str())),
						("icon", json!(b.icon)),
					])
				})
				.collect();
			node_fields(vec![
				("id", json!(c.id)),
				("column", json!(c.column)),
				("lane", json!(c.lane)),
				("group", json!(c.group)),
				("title", json!(c.title)),
				("ref", json!(c.reference)),
				("href", json!(c.href)),
				(
					"entity",
					c.entity
						.map_or(Value::Null, |(kind, id)| json!({ "kind": kind, "id": id })),
				),
				("payload", c.payload.unwrap_or(Value::Null)),
				(
					"badges",
					if badges.is_empty() {
						Value::Null
					} else {
						Value::Array(badges)
					},
				),
				("properties", c.properties.unwrap_or(Value::Null)),
			])
		})
		.collect();
	node(
		"board",
		vec![
			("columns", Value::Array(columns)),
			(
				"lanes",
				if lanes.is_empty() {
					Value::Null
				} else {
					Value::Array(lanes)
				},
			),
			("cards", Value::Array(cards)),
			("onMove", on_move.unwrap_or(Value::Null)),
			(
				"defs",
				if defs.is_empty() {
					Value::Null
				} else {
					Value::Array(defs)
				},
			),
		],
	)
}

/// Typed properties with their values; changing one posts `on_change` with
/// `{…on_change.payload, properties: {<name>: <value>}}`. `defs` are property
/// definitions as Issues lists them (`name`, `kind`, `label`, `options`, …).
pub fn property_editor(defs: Vec<Value>, values: Value, on_change: Option<Value>) -> Node {
	node(
		"propertyEditor",
		vec![
			("defs", Value::Array(defs)),
			("values", values),
			("onChange", on_change.unwrap_or(Value::Null)),
		],
	)
}

/// Markdown shown rendered with an editor; saving posts `on_save` with
/// `{…on_save.payload, <name>: <text>}`.
pub fn markdown_editor(name: &str, value: &str, label: Option<&str>, on_save: Option<Value>) -> Node {
	node(
		"markdownEditor",
		vec![
			("name", json!(name)),
			("value", json!(value)),
			("label", json!(label)),
			("onSave", on_save.unwrap_or(Value::Null)),
		],
	)
}

/// A [`heading`] edited in place: saving posts `on_save` with
/// `{…on_save.payload, <name>: <text>}`. Without `on_save` it is a heading.
pub fn heading_editable(
	text: &str,
	level: u8,
	subtitle: Option<&str>,
	name: &str,
	max_length: Option<u32>,
	on_save: Option<Value>,
) -> Node {
	let editable = on_save.is_some();
	node(
		"heading",
		vec![
			("text", json!(text)),
			("level", json!(level.clamp(2, 4))),
			("subtitle", json!(subtitle)),
			("name", if editable { json!(name) } else { Value::Null }),
			(
				"maxLength",
				if editable { json!(max_length) } else { Value::Null },
			),
			("onSave", on_save.unwrap_or(Value::Null)),
		],
	)
}

/// A [`link`] or [`link_button`] that opens its page (of the same extension)
/// in a dialog over the current one, and follows `shortcut` (`c`), a key
/// pressed while no field has focus.
pub fn in_dialog(mut link: Node, shortcut: Option<&str>) -> Node {
	if let Some(map) = link.as_object_mut() {
		map.insert("dialog".to_string(), json!(true));
		if let Some(key) = shortcut {
			map.insert("shortcut".to_string(), json!(key));
		}
	}
	link
}

/// A [`property_editor`] laid out for a page's aside: one row per property,
/// each edited on its own and saved as soon as it changes.
pub fn property_sidebar(defs: Vec<Value>, values: Value, on_change: Option<Value>) -> Node {
	let mut editor = property_editor(defs, values, on_change);
	editor["layout"] = json!("sidebar");
	editor
}

/// A Markdown editor for writing something new (a comment): always open, it
/// posts `on_save` with `{…on_save.payload, <name>: <text>}` from a button
/// reading `submit_text`, and empties once that succeeds.
pub fn markdown_composer(name: &str, placeholder: Option<&str>, submit_text: &str, on_save: Value) -> Node {
	node(
		"markdownEditor",
		vec![
			("name", json!(name)),
			("value", json!("")),
			("placeholder", json!(placeholder)),
			("variant", json!("composer")),
			("submitText", json!(submit_text)),
			("onSave", on_save),
		],
	)
}

/// A page's content beside a narrower aside, which moves under it on narrow
/// screens.
pub fn split(main: Vec<Node>, aside: Vec<Node>) -> Node {
	node(
		"split",
		vec![
			("main", Value::Array(main)),
			(
				"aside",
				if aside.is_empty() {
					Value::Null
				} else {
					Value::Array(aside)
				},
			),
		],
	)
}

/// A field of a [`compose`]: its name, placeholder and most characters.
#[derive(Clone, Copy, Debug, Default)]
pub struct ComposeField<'a> {
	pub name: &'a str,
	pub placeholder: Option<&'a str>,
	pub max_length: Option<u32>,
}

impl ComposeField<'_> {
	fn json(&self) -> Value {
		node_fields(vec![
			("name", json!(self.name)),
			("placeholder", json!(self.placeholder)),
			("maxLength", json!(self.max_length)),
		])
	}
}

/// Writing a new entity: a title, an optional Markdown body and pickers for
/// `defs` starting at `values`. Submitting posts `action` with
/// `{…payload, <title>: <text>, <body>: <text>, properties: {…}}` (only those
/// changed from `values`); `more` labels a toggle that keeps the composer open for
/// another.
pub fn compose(
	title: ComposeField,
	body: Option<ComposeField>,
	defs: Vec<Value>,
	values: Value,
	submit_text: &str,
	action: Value,
	more: Option<&str>,
) -> Node {
	node(
		"compose",
		vec![
			("title", title.json()),
			("body", body.map_or(Value::Null, |b| b.json())),
			(
				"defs",
				if defs.is_empty() {
					Value::Null
				} else {
					Value::Array(defs)
				},
			),
			(
				"values",
				if values.as_object().is_some_and(|v| !v.is_empty()) {
					values
				} else {
					Value::Null
				},
			),
			("submit", json!({ "text": submit_text, "action": action })),
			("more", json!(more)),
		],
	)
}

/// A change's diff, which the web renders from Git itself, with annotations
/// `(path, line, text)` beside their lines.
pub fn diff(git_ref: &str, path: Option<&str>, annotations: &[(&str, u32, &str)]) -> Node {
	let annotations: Vec<Value> = annotations
		.iter()
		.map(|(path, line, text)| json!({ "path": path, "line": line, "text": text }))
		.collect();
	node(
		"diff",
		vec![
			("ref", json!(git_ref)),
			("path", json!(path)),
			(
				"annotations",
				if annotations.is_empty() {
					Value::Null
				} else {
					Value::Array(annotations)
				},
			),
		],
	)
}

/// What `head` adds to `base`: the commits only `head` has and one diff of
/// every file they touch, from where the two histories meet.
pub fn diff_range(base: &str, head: &str) -> Node {
	node("diff", vec![("ref", json!(head)), ("base", json!(base))])
}

/// Who gets or loses which permission when what `head` adds to `base` lands, as the forge works
/// it out from the two configurations. Nothing shows when nobody does.
pub fn access_changes(base: &str, head: &str) -> Node {
	node("accessChanges", vec![("ref", json!(head)), ("base", json!(base))])
}

/// A query column: the row field `key`, its title and how it is shown
/// (`text`, `number`, `date`, `person`, `link`, `badge`, `id`, `icon`,
/// `chips`). The rest is optional (`..Default::default()`):
///
/// - `place`, in a list layout: `lead`, `title`, `aside` or `meta` (by default
///   an icon leads, the first text column is the title, an id sits beside it,
///   a date aside and the rest below);
/// - `prefix`: text before the value (`by`; an id's default is `#`);
/// - `tones` and `icons`: a badge's or icon's tone and an icon's name by value;
/// - `defs`: for chips, the field of the tool's result holding the property
///   definitions that type and colour them, and `limit` the most shown.
#[derive(Default)]
pub struct QueryColumn<'a> {
	pub key: &'a str,
	pub title: &'a str,
	pub kind: Option<&'a str>,
	pub place: Option<&'a str>,
	pub prefix: Option<&'a str>,
	pub tones: &'a [(&'a str, Tone)],
	pub icons: &'a [(&'a str, &'a str)],
	pub defs: Option<&'a str>,
	pub limit: Option<u8>,
}

fn map_of(pairs: impl Iterator<Item = (String, Value)>) -> Value {
	let map: Map<String, Value> = pairs.collect();
	if map.is_empty() {
		Value::Null
	} else {
		Value::Object(map)
	}
}

/// Rows from one of the extension's read tools, which the web calls itself:
/// `items` is the result's field holding the rows; with `paginate` (`param`,
/// `next`) the web calls again with `args[param] = result[next]` until it is
/// null. `row_href` is a relative path template (`issues/{number}`).
pub fn query(
	tool: &str,
	args: Value,
	items: &str,
	columns: &[QueryColumn],
	row_href: Option<&str>,
	paginate: Option<(&str, &str)>,
) -> Node {
	let columns: Vec<Value> = columns
		.iter()
		.map(|c| {
			node_fields(vec![
				("key", json!(c.key)),
				("title", json!(c.title)),
				("kind", json!(c.kind)),
				("place", json!(c.place)),
				("prefix", json!(c.prefix)),
				(
					"tones",
					map_of(c.tones.iter().map(|(v, t)| ((*v).to_owned(), json!(t.as_str())))),
				),
				(
					"icons",
					map_of(c.icons.iter().map(|(v, i)| ((*v).to_owned(), json!(i)))),
				),
				("defs", json!(c.defs)),
				("limit", json!(c.limit)),
			])
		})
		.collect();
	node(
		"query",
		vec![
			("tool", json!(tool)),
			("args", args),
			("items", json!(items)),
			("columns", Value::Array(columns)),
			("rowHref", json!(row_href)),
			(
				"paginate",
				paginate.map_or(
					Value::Null,
					|(param, next)| json!({ "param": param, "next": next }),
				),
			),
		],
	)
}

/// A [`query`] shown as a list of two-line rows rather than a table: a
/// column's `place` says where its cell goes.
pub fn query_list(
	tool: &str,
	args: Value,
	items: &str,
	columns: &[QueryColumn],
	row_href: Option<&str>,
	paginate: Option<(&str, &str)>,
) -> Node {
	let mut node = query(tool, args, items, columns, row_href, paginate);
	if let Some(map) = node.as_object_mut() {
		map.insert("layout".to_owned(), json!("list"));
	}
	node
}

/// One entry of a [`timeline`]: when (Unix ms), who (an account id or DID),
/// what.
///
/// Optional (`..Default::default()`): `tone`, `icon` (of the web's set),
/// `body` (a node under the line) and `comment`, which shows the entry as the
/// actor's words: `body` in a bubble under who and when.
#[derive(Clone, Debug, Default)]
pub struct Moment {
	pub time: u64,
	pub actor: Option<String>,
	pub text: String,
	pub tone: Option<Tone>,
	pub icon: Option<String>,
	pub body: Option<Node>,
	pub comment: bool,
}

/// Entries in time order.
pub fn timeline(items: Vec<Moment>) -> Node {
	let items: Vec<Value> = items
		.into_iter()
		.map(|m| {
			let actor = m.actor.map_or(Value::Null, |id| {
				let mut person = person(id);
				if let Some(map) = person.as_object_mut() {
					map.remove("t");
				}
				person
			});
			node_fields(vec![
				("time", json!(m.time)),
				("actor", actor),
				("text", json!(m.text)),
				("tone", json!(m.tone.map(Tone::as_str))),
				("icon", json!(m.icon)),
				("body", m.body.unwrap_or(Value::Null)),
				("variant", if m.comment { json!("comment") } else { Value::Null }),
			])
		})
		.collect();
	node("timeline", vec![("items", Value::Array(items))])
}

/// A filter of a [`filter_bar`]: `kind` is `select`, `text` or `toggle`.
/// Optional (`..Default::default()`): `placeholder` (a text field's, or a
/// select's empty choice, null, offered first), `variant` (`segmented` or
/// `dropdown`) and `counts`, shown beside the options in their order.
#[derive(Default)]
pub struct Filter<'a> {
	pub name: &'a str,
	pub label: Option<&'a str>,
	pub kind: &'a str,
	pub options: &'a [(&'a str, &'a str)],
	pub value: Option<Value>,
	pub placeholder: Option<&'a str>,
	pub variant: Option<&'a str>,
	pub counts: &'a [i64],
}

/// Filters; changing one renders the contribution again with props
/// `{<name>: <value>}` merged.
pub fn filter_bar(filters: &[Filter]) -> Node {
	filter_bar_with(filters, false, Vec::new())
}

/// A [`filter_bar`] with a button that renders the contribution again
/// (`refresh`) and nodes at its end (a [`link_button`], say).
pub fn filter_bar_with(filters: &[Filter], refresh: bool, end: Vec<Node>) -> Node {
	let filters: Vec<Value> = filters
		.iter()
		.map(|f| {
			let options: Vec<Value> = f
				.options
				.iter()
				.enumerate()
				.map(|(i, (value, label))| {
					node_fields(vec![
						("value", json!(value)),
						("label", json!(label)),
						("count", json!(f.counts.get(i))),
					])
				})
				.collect();
			node_fields(vec![
				("name", json!(f.name)),
				("label", json!(f.label)),
				("kind", json!(f.kind)),
				(
					"options",
					if options.is_empty() {
						Value::Null
					} else {
						Value::Array(options)
					},
				),
				("value", f.value.clone().unwrap_or(Value::Null)),
				("placeholder", json!(f.placeholder)),
				("variant", json!(f.variant)),
			])
		})
		.collect();
	node(
		"filterBar",
		vec![
			("filters", Value::Array(filters)),
			("refresh", if refresh { json!(true) } else { Value::Null }),
			(
				"end",
				if end.is_empty() {
					Value::Null
				} else {
					Value::Array(end)
				},
			),
		],
	)
}

/// A status of a [`decision_log`], in lifecycle order, with how the web shows it.
pub struct DecisionStatus<'a> {
	pub value: &'a str,
	pub label: &'a str,
	pub tone: Tone,
}

/// A log of decision records: numbered Markdown files in a directory of the
/// default branch, each with a status, owners and a date in its front matter
/// or headings. The web reads the first of `paths` that exists.
pub struct DecisionLog<'a> {
	pub title: &'a str,
	/// Repository-relative directories to look in, in order.
	pub paths: &'a [String],
	pub statuses: &'a [DecisionStatus<'a>],
	/// Flag records that name no owner.
	pub require_owner: bool,
	/// The record shown: its number or file name without `.md`.
	pub selected: Option<&'a str>,
}

pub fn decision_log(log: &DecisionLog<'_>) -> Node {
	let statuses = log
		.statuses
		.iter()
		.map(|s| json!({ "value": s.value, "label": s.label, "tone": s.tone.as_str() }))
		.collect();
	node(
		"decisionLog",
		vec![
			("title", json!(log.title)),
			("paths", json!(log.paths)),
			("statuses", Value::Array(statuses)),
			("requireOwner", json!(log.require_owner)),
			("selected", json!(log.selected)),
		],
	)
}

/// An object of the fields that are not null.
fn node_fields(fields: Vec<(&str, Value)>) -> Value {
	let mut map = Map::new();
	for (key, value) in fields {
		if !value.is_null() {
			map.insert(key.to_string(), value);
		}
	}
	Value::Object(map)
}

/// `on-action` results: `{v: 2, toast?, navigate?, render?, invalidate?}`.
/// Combine them with [`result::and`].
pub mod result {
	use super::Tone;
	use serde_json::{Value, json};

	pub fn ok() -> Value {
		json!({ "v": 2 })
	}

	pub fn toast(tone: Tone, text: &str) -> Value {
		json!({ "v": 2, "toast": { "tone": tone.as_str(), "text": text } })
	}

	/// A document shown in place of the view the action came from.
	pub fn render(doc: Value) -> Value {
		json!({ "v": 2, "render": doc })
	}

	/// `path` is a forge path (`/…`) or a path relative to the extension's
	/// base page (`42`, `boards/triage`), as links are.
	pub fn navigate(path: &str) -> Value {
		json!({ "v": 2, "navigate": path })
	}

	/// The extension's pages and slot contributions (by id) to render again;
	/// the manifest's `invalidates` for the action is applied as well.
	pub fn invalidate(contribution_ids: &[&str]) -> Value {
		json!({ "v": 2, "invalidate": contribution_ids })
	}

	/// `a` with `b`'s fields added.
	pub fn and(mut a: Value, b: Value) -> Value {
		if let (Some(a), Value::Object(b)) = (a.as_object_mut(), b) {
			a.extend(b);
		}
		a
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn nodes_drop_absent_optional_props() {
		assert_eq!(empty("Nothing", None), json!({ "t": "empty", "text": "Nothing" }));
		assert_eq!(
			empty("Nothing", Some("why")),
			json!({ "t": "empty", "text": "Nothing", "body": "why" })
		);
		assert_eq!(code("x", None), json!({ "t": "code", "text": "x" }));
		assert_eq!(
			button("Go", action("go", None, None), None),
			json!({ "t": "button", "text": "Go", "action": { "id": "go" } })
		);
	}

	#[test]
	fn a_document_with_containers_and_cells() {
		let d = doc(section(
			"Secrets",
			vec![
				badge("2 found", Tone::Danger),
				table(&["Path", "Line"], vec![vec![json!("a.env"), json!(3)]]),
				kv(vec![("Verdict".into(), json!("veto"))]),
			],
		));
		assert_eq!(d["v"], 2);
		assert_eq!(d["root"]["t"], "section");
		assert_eq!(d["root"]["title"], "Secrets");
		assert_eq!(
			d["root"]["children"][0],
			json!({ "t": "badge", "text": "2 found", "tone": "danger" })
		);
		assert_eq!(d["root"]["children"][1]["rows"], json!([["a.env", 3]]));
		assert_eq!(
			d["root"]["children"][2]["items"],
			json!([{ "k": "Verdict", "v": "veto" }])
		);
	}

	#[test]
	fn heading_levels_are_clamped_and_refresh_is_kept() {
		assert_eq!(heading("H", 9)["level"], 4);
		assert_eq!(heading("H", 1)["level"], 2);
		assert_eq!(
			doc_refreshing(text("x"), &["gate.decided"])["refreshOn"],
			json!(["gate.decided"])
		);
		assert_eq!(result::toast(Tone::Success, "done")["toast"]["tone"], "success");
	}

	#[test]
	fn a_person_is_an_account_or_did_node() {
		assert_eq!(
			person("acct_01jdzx3v6q8k9m2n4p5r7s8t9w"),
			json!({ "t": "person", "account": "acct_01jdzx3v6q8k9m2n4p5r7s8t9w" })
		);
		assert_eq!(
			person("did:plc:ewvi7nxzyoun6zhxrhs64oiz"),
			json!({ "t": "person", "did": "did:plc:ewvi7nxzyoun6zhxrhs64oiz" })
		);
		// The SDK passes the value through; the host refuses one that is not a DID.
		assert_eq!(person("admin"), json!({ "t": "person", "did": "admin" }));
	}

	#[test]
	fn a_form_with_fields() {
		let f = form(
			vec![input("title", Some("Title"), true), textarea("body", None, false)],
			"Create",
			action("create", None, None),
		);
		assert_eq!(
			f,
			json!({
				"t": "form",
				"fields": [
					{ "t": "input", "name": "title", "label": "Title", "required": true },
					{ "t": "textarea", "name": "body" },
				],
				"submit": { "text": "Create", "action": { "id": "create" } },
			})
		);
	}

	fn schema() -> Value {
		serde_json::from_str(include_str!("../../../tartan-ui.schema.json")).expect("the schema is JSON")
	}

	fn assert_valid(schema: &Value, instance: &Value) {
		let validator = jsonschema::validator_for(schema).expect("the schema compiles");
		let errors: Vec<String> = validator
			.iter_errors(instance)
			.map(|e| format!("{e} at {}", e.instance_path))
			.collect();
		assert!(errors.is_empty(), "{instance}\n{errors:#?}");
	}

	fn assert_invalid(schema: &Value, instance: &Value) {
		let validator = jsonschema::validator_for(schema).expect("the schema compiles");
		assert!(!validator.is_valid(instance), "{instance} should be invalid");
	}

	/// A document using every builder.
	fn everything() -> Value {
		let move_card = action("move", Some(json!({ "board": "triage" })), None);
		doc_refreshing(
			stack(vec![
				row(vec![heading("Board", 2), badge("3 open", Tone::Info)]),
				heading_subtitled("Triage", 2, "Lanes by priority"),
				nav(
					"Boards",
					&[
						NavItem {
							text: "Triage",
							href: "triage".into(),
							icon: Some("project"),
							note: None,
							current: true,
						},
						NavItem {
							text: "Gateway",
							href: "gateway".into(),
							icon: Some("project"),
							note: Some("crates/gateway"),
							current: false,
						},
					],
				),
				link_button("New issue", "new", Some("plus"), true),
				grid(vec![stat("Open", 3.0), stat("Closed", 1.0)], 2),
				card(vec![
					text("plain"),
					text_toned("warn", Tone::Warning),
					mono("x = 1"),
					label("L"),
				]),
				section(
					"S",
					vec![
						divider(),
						empty("Nothing", Some("why")),
						markdown("**md**"),
						code("fn x()", Some("rust")),
					],
				),
				link("Issue 3", "issues/3"),
				link("Home", "/acme/web"),
				link("Docs", "https://example.com/docs"),
				decision_log(&DecisionLog {
					title: "Decisions",
					paths: &["docs/adr".into(), "adr".into()],
					statuses: &[DecisionStatus {
						value: "accepted",
						label: "Accepted",
						tone: Tone::Success,
					}],
					require_owner: true,
					selected: Some("7"),
				}),
				person("acct_01jdzx3v6q8k9m2n4p5r7s8t9w"),
				person("did:plc:ewvi7nxzyoun6zhxrhs64oiz"),
				kv(vec![
					("State".into(), json!("open")),
					("Who".into(), person("did:web:rawkode.dev")),
				]),
				alert(Tone::Danger, "Careful", Some(text("body"))),
				table(
					&["A", "B"],
					vec![vec![json!("a"), json!(1)], vec![json!(null), text("t")]],
				),
				list(vec![text("one")]),
				button("Go", action("go", None, Some("Sure?")), Some(Tone::Success)),
				form(
					vec![
						input("title", Some("Title"), true),
						textarea("body", None, false),
						select(
							"state",
							Some("State"),
							&[("open", "Open"), ("closed", "Closed")],
							Some("open"),
						),
						checkbox("notify", Some("Notify"), true),
					],
					"Create",
					action("create", None, None),
				),
				markdown_library(
					"Docs",
					&[Collection {
						label: "Guides",
						path: "docs",
						index: "intro.md",
						..Default::default()
					}],
				),
				markdown_library_with_outline(
					"Specs",
					&[Collection {
						label: "Changes",
						path: "changes",
						index: "proposal.md",
						branches: true,
						proposals: Some(("proposals", "pull")),
						progress: Some("tasks.md"),
						..Default::default()
					}],
					Some(&Outline {
						label: "Decisions",
						file: "design.md",
						section: "Decisions",
						from: &["changes"],
					}),
				),
				board(
					&[
						Column {
							id: "todo",
							title: "To do",
							tone: None,
						},
						Column {
							id: "done",
							title: "Done",
							tone: Some(Tone::Success),
						},
					],
					&[Lane {
						id: "alice",
						title: "Alice",
						header: Some(person("did:plc:ewvi7nxzyoun6zhxrhs64oiz")),
					}],
					vec![Card {
						id: "1".into(),
						column: "todo",
						lane: Some("alice"),
						group: Some("P1"),
						title: "One".into(),
						reference: Some("#1".into()),
						href: Some("issues/1".into()),
						entity: Some(("issue", "1".into())),
						payload: Some(json!({ "number": 1 })),
						badges: vec![CardBadge {
							text: "closed".into(),
							tone: Tone::Muted,
							icon: Some("issue-closed".into()),
						}],
						properties: Some(json!({ "status": "todo" })),
					}],
					Some(move_card),
					vec![
						json!({ "name": "status", "kind": "select", "options": ["todo", "done"], "colors": { "todo": "moss" } }),
					],
				),
				property_editor(
					vec![json!({ "name": "status", "kind": "select", "options": ["todo", "done"] })],
					json!({ "status": "todo" }),
					Some(action("update", Some(json!({ "number": 1 })), None)),
				),
				markdown_editor(
					"body",
					"Hello",
					Some("Body"),
					Some(action("update", Some(json!({ "number": 1 })), None)),
				),
				diff("main", Some("src/lib.rs"), &[("src/lib.rs", 3, "here")]),
				diff_range("main", "topic"),
				access_changes("main", "topic"),
				spec_review("review", json!({ "number": 1 })),
				review_draft(&ReviewDraft {
					id: "1".into(),
					sha: "h1",
					since: Some("h0"),
					notes: vec![
						json!({ "kind": "answer", "question": "Which?", "body": "This", "sha": "h0", "at": 1 }),
					],
					payload: json!({ "pull": 1, "sha": "h1" }),
					approve: None,
					send_back: Some("no"),
				}),
				or_projects(
					markdown_library(
						"Docs",
						&[Collection {
							label: "Guides",
							path: "docs",
							index: "intro.md",
							..Default::default()
						}],
					),
					"docs",
				),
				query(
					"list",
					json!({ "state": "open" }),
					"issues",
					&[
						QueryColumn {
							key: "number",
							title: "#",
							kind: Some("number"),
							..Default::default()
						},
						QueryColumn {
							key: "title",
							title: "Title",
							..Default::default()
						},
					],
					Some("issues/{number}"),
					Some(("before", "nextBefore")),
				),
				query_list(
					"list",
					json!({ "state": "open" }),
					"issues",
					&[
						QueryColumn {
							key: "state",
							title: "State",
							kind: Some("icon"),
							tones: &[("open", Tone::Success), ("closed", Tone::Muted)],
							icons: &[("open", "issue-opened"), ("closed", "issue-closed")],
							..Default::default()
						},
						QueryColumn {
							key: "title",
							title: "Title",
							..Default::default()
						},
						QueryColumn {
							key: "number",
							title: "Number",
							kind: Some("id"),
							..Default::default()
						},
						QueryColumn {
							key: "updatedAt",
							title: "Updated",
							kind: Some("date"),
							..Default::default()
						},
						QueryColumn {
							key: "author",
							title: "Author",
							kind: Some("person"),
							prefix: Some("by"),
							..Default::default()
						},
						QueryColumn {
							key: "project",
							title: "Project",
							kind: Some("badge"),
							place: Some("meta"),
							..Default::default()
						},
						QueryColumn {
							key: "properties",
							title: "Properties",
							kind: Some("chips"),
							defs: Some("properties"),
							limit: Some(6),
							..Default::default()
						},
					],
					Some("issues/{number}"),
					None,
				),
				timeline(vec![
					Moment {
						time: 1,
						actor: Some("acct_01jdzx3v6q8k9m2n4p5r7s8t9w".into()),
						text: "opened".into(),
						tone: Some(Tone::Muted),
						..Default::default()
					},
					Moment {
						time: 2,
						actor: Some("did:plc:ewvi7nxzyoun6zhxrhs64oiz".into()),
						text: "commented".into(),
						icon: Some("comment".into()),
						body: Some(markdown("Looks good")),
						comment: true,
						..Default::default()
					},
				]),
				split(
					vec![heading_editable(
						"Crash on push",
						2,
						Some("#1"),
						"title",
						Some(200),
						Some(action("update", Some(json!({ "number": 1 })), None)),
					)],
					vec![property_sidebar(
						vec![json!({ "name": "status", "kind": "select", "options": ["todo", "done"] })],
						json!({ "status": "todo" }),
						Some(action("update", Some(json!({ "number": 1 })), None)),
					)],
				),
				markdown_composer(
					"body",
					Some("Leave a comment"),
					"Comment",
					action("comment", Some(json!({ "number": 1 })), None),
				),
				in_dialog(link_button("New issue", "new", Some("plus"), true), Some("c")),
				compose(
					ComposeField {
						name: "title",
						placeholder: Some("Issue title"),
						max_length: Some(200),
					},
					Some(ComposeField {
						name: "body",
						placeholder: Some("Add a description…"),
						max_length: Some(20000),
					}),
					vec![json!({ "name": "status", "kind": "select", "options": ["todo", "done"] })],
					json!({ "status": "todo" }),
					"Create issue",
					action("create", None, None),
					Some("Create more"),
				),
				filter_bar(&[Filter {
					name: "state",
					label: Some("State"),
					kind: "select",
					options: &[("open", "Open")],
					value: Some(json!("open")),
					..Default::default()
				}]),
				filter_bar_with(
					&[
						Filter {
							name: "state",
							kind: "select",
							options: &[("open", "Open"), ("closed", "Closed"), ("all", "All")],
							counts: &[7, 1, 8],
							value: Some(json!("open")),
							variant: Some("segmented"),
							..Default::default()
						},
						Filter {
							name: "q",
							kind: "text",
							placeholder: Some("Search titles or #number"),
							..Default::default()
						},
						Filter {
							name: "project",
							kind: "select",
							options: &[("web", "web")],
							placeholder: Some("All projects"),
							variant: Some("dropdown"),
							..Default::default()
						},
					],
					true,
					vec![link_button("New issue", "new", Some("plus"), true)],
				),
			]),
			&["x.issues.*.issue.updated"],
		)
	}

	#[test]
	fn every_builder_validates_against_the_schema() {
		assert_valid(&schema(), &everything());
	}

	#[test]
	fn every_schema_node_has_a_builder() {
		let used = everything().to_string();
		let schema = schema();
		for node in schema["$defs"]["node"]["oneOf"].as_array().expect("nodes") {
			let name = node["$ref"].as_str().expect("ref").trim_start_matches("#/$defs/");
			assert!(
				used.contains(&format!("\"t\":\"{name}\"")),
				"no builder emits {name}"
			);
		}
	}

	#[test]
	fn action_results_validate_against_the_schema() {
		let mut schema = schema();
		schema["$ref"] = json!("#/$defs/actionResult");
		for result in [
			result::ok(),
			result::toast(Tone::Success, "Moved"),
			result::render(doc(text("x"))),
			result::navigate("/acme/web/-/issues/3"),
			result::navigate("3"),
			result::invalidate(&["board"]),
			result::and(
				result::toast(Tone::Info, "ok"),
				result::invalidate(&["board", "issue-board"]),
			),
		] {
			assert_valid(&schema, &result);
		}
		assert_invalid(&schema, &json!({ "v": 2, "refresh": ["board"] }));
		assert_invalid(&schema, &json!({ "v": 2, "navigate": "javascript:alert(1)" }));
	}

	#[test]
	fn the_schema_refuses_what_the_host_refuses() {
		let schema = schema();
		for bad in [
			doc(link("x", "javascript:alert(1)")),
			doc(link("x", "data:text/html,x")),
			doc(link("x", "//evil.example")),
			json!({ "v": 2, "root": { "t": "html", "html": "<b>" } }),
			json!({ "v": 1, "root": text("x") }),
			doc(json!({ "t": "badge", "text": "x", "tone": "red" })),
			doc(nav(
				"Boards",
				&[NavItem {
					text: "x",
					href: "javascript:alert(1)".into(),
					icon: None,
					note: None,
					current: false,
				}],
			)),
			doc(link_button("x", "data:text/html,x", Some("plus"), true)),
			doc(json!({ "t": "link", "text": "x", "href": "x", "icon": "Not An Icon" })),
			doc(json!({ "t": "query", "tool": "list", "items": "issues",
				"columns": [{ "key": "state", "title": "State", "kind": "icon", "tones": { "open": "red" } }] })),
		] {
			assert_invalid(&schema, &bad);
		}
	}
}
