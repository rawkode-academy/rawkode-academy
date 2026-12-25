//! What an extension contributes to the forge's UI (spec: extension-contributions): pages,
//! slot contributions, actions and commands, declared in the manifest's `contributes` and
//! checked against the host's slot catalogue when the package is registered.
//!
//! The catalogue is the host's, versioned as [`SLOT_CATALOGUE`]: each slot fixes where its
//! contributions appear, whether they own a page or render in place, the context the host
//! gives their `render` calls, and the least right a contribution there may ask for.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The slot catalogue's name and version. A slot is added in a new minor version of the
/// world; changing or removing one needs a new catalogue version.
pub const SLOT_CATALOGUE: &str = "tartan-slots@1";

/// A right a principal holds and a contribution, action or command needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Right {
    /// Reading: `GET` routes, renders and read tools.
    Read,
    /// Participating: the tools and actions an extension declares `participate`, such as
    /// opening an issue or commenting. Participants and owners hold it.
    Participate,
    /// Changing data: tools and actions.
    Write,
    /// Administering the forge.
    Admin,
}

impl Right {
    /// The right's name.
    pub fn as_str(self) -> &'static str {
        match self {
            Right::Read => "read",
            Right::Participate => "participate",
            Right::Write => "write",
            Right::Admin => "admin",
        }
    }

    /// The right named `name`.
    pub fn parse(name: &str) -> Option<Right> {
        match name {
            "read" => Some(Right::Read),
            "participate" => Some(Right::Participate),
            "write" => Some(Right::Write),
            "admin" => Some(Right::Admin),
            _ => None,
        }
    }

    /// The access level of a caller holding `names`, for tool calls: `write`, else
    /// `participate`, else `read`.
    pub fn level<S: AsRef<str>>(names: &[S]) -> Right {
        let held = Right::set(names);
        if held.contains(&Right::Write) {
            Right::Write
        } else if held.contains(&Right::Participate) {
            Right::Participate
        } else {
            Right::Read
        }
    }

    /// A tool's declared `access` in its manifest entry: `read`, `participate` or `write`;
    /// missing or unknown is `write`.
    pub fn tool_access(tool: &Value) -> Right {
        match tool["access"].as_str() {
            Some("read") => Right::Read,
            Some("participate") => Right::Participate,
            _ => Right::Write,
        }
    }

    /// The rights among `names`; unknown names are ignored.
    pub fn set<S: AsRef<str>>(names: &[S]) -> BTreeSet<Right> {
        names
            .iter()
            .filter_map(|n| Right::parse(n.as_ref()))
            .collect()
    }
}

/// Where a slot's contributions live.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SlotScope {
    /// A repository's pages; served for the repository the installation is on.
    Repo,
    /// The org's pages. Installations are on repositories, so these are reserved: they are
    /// checked but not served until org pages aggregate repository installations.
    Org,
}

/// The context a slot's renders get beyond the repository and the viewer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ContextField {
    /// The page route's parameters.
    Route,
    /// A Git ref or JJ change the view is at.
    GitRef,
    /// A file path in the repository.
    Path,
    /// The entity the view is about; the slot's parameter, if any, fixes its kind.
    Entity,
}

/// What a slot's parameter (`entity.panel:<kind>`, `file.renderer:<glob>`) is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SlotParameter {
    /// An entity kind, such as `issue`.
    EntityKind,
    /// A file glob, such as `*.md` or `docs/**/*.adoc`.
    FileGlob,
}

/// One slot of the catalogue.
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SlotSpec {
    /// The slot's name, without its parameter.
    pub name: &'static str,
    /// What follows `:` in a contribution's slot, if the slot takes a parameter.
    pub parameter: Option<SlotParameter>,
    /// Where it appears.
    pub scope: SlotScope,
    /// Whether a contribution opens one of the extension's pages (`page`) rather than
    /// rendering in place (`render`). Commands do neither: they run an action.
    pub kind: SlotKind,
    /// The context the host gives renders in this slot.
    pub context: &'static [ContextField],
    /// The least right a contribution here may declare.
    pub min_right: Right,
    /// Where the web shows it.
    pub placement: &'static str,
}

/// How a slot's contributions are shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SlotKind {
    /// Opens a page of the extension.
    Page,
    /// Renders in place.
    Render,
    /// Runs an action.
    Command,
}

use ContextField::{Entity, GitRef, Path, Route};

/// The slot catalogue, [`SLOT_CATALOGUE`].
pub const SLOTS: &[SlotSpec] = &[
    SlotSpec {
        name: "repo.tab",
        parameter: None,
        scope: SlotScope::Repo,
        kind: SlotKind::Page,
        context: &[Route],
        min_right: Right::Read,
        placement: "A tab in the repository's navigation; the page it opens fills the repository view.",
    },
    SlotSpec {
        name: "repo.page",
        parameter: None,
        scope: SlotScope::Repo,
        kind: SlotKind::Page,
        context: &[Route],
        min_right: Right::Read,
        placement: "A page of the repository without a tab, reached by links.",
    },
    SlotSpec {
        name: "repo.overview.widget",
        parameter: None,
        scope: SlotScope::Repo,
        kind: SlotKind::Render,
        context: &[],
        min_right: Right::Read,
        placement: "A card on the repository's overview, beside the README.",
    },
    SlotSpec {
        name: "repo.sidebar",
        parameter: None,
        scope: SlotScope::Repo,
        kind: SlotKind::Render,
        context: &[],
        min_right: Right::Read,
        placement: "A section of the repository's sidebar.",
    },
    SlotSpec {
        name: "entity.panel",
        parameter: Some(SlotParameter::EntityKind),
        scope: SlotScope::Repo,
        kind: SlotKind::Render,
        context: &[Entity],
        min_right: Right::Read,
        placement: "A panel on an entity's page (an issue, a change), below its own content.",
    },
    SlotSpec {
        name: "entity.view",
        parameter: Some(SlotParameter::EntityKind),
        scope: SlotScope::Repo,
        kind: SlotKind::Render,
        context: &[Entity],
        min_right: Right::Read,
        placement: "A view of an entity (a pull request), one switch away from its page's own content.",
    },
    SlotSpec {
        name: "file.renderer",
        parameter: Some(SlotParameter::FileGlob),
        scope: SlotScope::Repo,
        kind: SlotKind::Render,
        context: &[GitRef, Path],
        min_right: Right::Read,
        placement: "Replaces the file view for files matching the glob, with a toggle back to the source.",
    },
    SlotSpec {
        name: "file.decorator",
        parameter: None,
        scope: SlotScope::Repo,
        kind: SlotKind::Render,
        context: &[GitRef, Path],
        min_right: Right::Read,
        placement: "Above a file's view, for every file.",
    },
    SlotSpec {
        name: "change.panel",
        parameter: None,
        scope: SlotScope::Repo,
        kind: SlotKind::Render,
        context: &[GitRef, Entity],
        min_right: Right::Read,
        placement: "A panel on a JJ change's page; the entity is {kind: change, id: <change id>}.",
    },
    SlotSpec {
        name: "settings.repo",
        parameter: None,
        scope: SlotScope::Repo,
        kind: SlotKind::Render,
        context: &[],
        min_right: Right::Admin,
        placement: "A section of the repository's settings.",
    },
    SlotSpec {
        name: "command",
        parameter: None,
        scope: SlotScope::Repo,
        kind: SlotKind::Command,
        context: &[],
        min_right: Right::Read,
        placement: "An entry of the command palette on the repository's pages.",
    },
    SlotSpec {
        name: "org.dashboard.widget",
        parameter: None,
        scope: SlotScope::Org,
        kind: SlotKind::Render,
        context: &[],
        min_right: Right::Read,
        placement: "A card on the org's dashboard (reserved: not served yet).",
    },
    SlotSpec {
        name: "org.nav",
        parameter: None,
        scope: SlotScope::Org,
        kind: SlotKind::Page,
        context: &[Route],
        min_right: Right::Read,
        placement: "An entry of the org's navigation (reserved: not served yet).",
    },
];

/// A slot named in a manifest: its catalogue entry and parameter.
#[derive(Clone, Debug)]
pub struct Slot {
    /// The catalogue entry.
    pub spec: &'static SlotSpec,
    /// The parameter after `:`, if the slot takes one.
    pub parameter: Option<String>,
}

impl Slot {
    /// Looks `name` up in the catalogue: `repo.tab`, `entity.panel:issue`, `file.renderer:*.md`.
    pub fn parse(name: &str) -> Result<Slot, String> {
        let (base, parameter) = match name.split_once(':') {
            Some((base, parameter)) => (base, Some(parameter)),
            None => (name, None),
        };
        let spec = SLOTS
            .iter()
            .find(|spec| spec.name == base)
            .ok_or_else(|| format!("slot {name:?} is not in the catalogue {SLOT_CATALOGUE}"))?;
        match (spec.parameter, parameter) {
            (None, None) => Ok(Slot {
                spec,
                parameter: None,
            }),
            (None, Some(_)) => Err(format!("slot {base} takes no parameter")),
            (Some(_), None) => Err(format!("slot {base} needs a parameter: {base}:<…>")),
            (Some(SlotParameter::EntityKind), Some(kind)) => {
                if valid_entity_kind(kind) {
                    Ok(Slot {
                        spec,
                        parameter: Some(kind.to_owned()),
                    })
                } else {
                    Err(format!(
                        "{name:?}: entity kind must match [a-z][a-z0-9_-]{{0,31}}"
                    ))
                }
            }
            (Some(SlotParameter::FileGlob), Some(pattern)) => {
                valid_glob(pattern).map_err(|error| format!("{name:?}: file glob: {error}"))?;
                Ok(Slot {
                    spec,
                    parameter: Some(pattern.to_owned()),
                })
            }
        }
    }

    /// Whether the slot provides `field` to renders.
    pub fn provides(&self, field: ContextField) -> bool {
        self.spec.context.contains(&field)
    }
}

/// A page an extension contributes: a view of its own under the repository, opened by a
/// `repo.tab`, `repo.page` or `org.nav` contribution.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Page {
    /// The page's id, a contribution id.
    pub id: String,
    /// Its route below the extension's base: segments of `[a-z0-9_-]`, `:param` or a final
    /// `:param?`, separated by `/`; empty for the base itself.
    pub route: String,
    /// Its title.
    pub title: String,
    /// The renderer `render` is called with; the page's id when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub render: Option<String>,
}

/// The most path patterns one `entity.view` may name.
const MAX_VIEW_PATHS: usize = 16;

/// A contribution to a slot of the catalogue.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SlotContribution {
    /// The slot: a catalogue name, with its parameter where it takes one.
    pub slot: String,
    /// The contribution's id.
    pub id: String,
    /// The page it opens, for slots that open pages.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<String>,
    /// The renderer, for slots that render in place; the contribution's id when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub render: Option<String>,
    /// Its title; a page's title when it opens one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The name of an icon of the web's icon set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// A key of the object `badges` returns, shown as a count beside the title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub badge: Option<String>,
    /// Globs of repository paths: an `entity.view` is offered only for an entity that changes a
    /// file one of them matches. Empty: for every entity of its kind.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paths: Vec<String>,
    /// The right a principal needs to see it and render it.
    #[serde(default = "read")]
    pub right: Right,
    /// Permissions that each do as well as the right (see [`crate::Held::allows`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allow: Vec<String>,
}

fn read() -> Right {
    Right::Read
}

fn write() -> Right {
    Right::Write
}

/// An action the extension's views may run through `on-action`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActionDecl {
    /// The action's id.
    pub id: String,
    /// The right a principal needs to run it: `participate`, `write` or `admin`.
    #[serde(default = "write")]
    pub right: Right,
    /// Permissions that each do as well as the right (see [`crate::Held::allows`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allow: Vec<String>,
    /// The payload's JSON Schema, or `{"$ref": "#/tools/<tool>/input"}` for a tool's input;
    /// resolved when the manifest is parsed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<Value>,
    /// The contributions (page or slot ids) whose views are stale once it ran.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub invalidates: Vec<String>,
    /// The event types (patterns) it may emit, for the web to refresh on.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub events: Vec<String>,
    /// What it does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// A command-palette entry that runs an action.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Command {
    /// The command's id, a contribution id.
    pub id: String,
    /// Its title.
    pub title: String,
    /// The action it runs.
    pub action: String,
    /// The right a principal needs to see it; at least the action's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub right: Option<Right>,
    /// The name of an icon of the web's icon set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
}

/// A manifest's `contributes`, checked.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Contributes {
    /// Pages.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pages: Vec<Page>,
    /// Slot contributions.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub slots: Vec<SlotContribution>,
    /// Actions.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<ActionDecl>,
    /// Commands.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub commands: Vec<Command>,
    /// Tools, as declared (their schemas are the extension's own).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<Value>,
    /// A protocol document in the package.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protocol: Option<String>,
}

/// What a `render` call renders: a page, or a slot contribution rendering in place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RenderTarget {
    /// The contribution id the views and `invalidate` name: the page's or the slot
    /// contribution's.
    pub contribution: String,
    /// The catalogue slot, with its parameter.
    pub slot: String,
    /// The renderer passed to `render`.
    pub renderer: String,
    /// The right needed.
    pub right: Right,
    /// Permissions that each do as well.
    pub allow: Vec<String>,
    /// The page's route pattern, for pages.
    pub route: Option<String>,
}

impl Contributes {
    /// Parses and checks a manifest's `contributes` (absent: nothing).
    pub fn parse(raw: Option<&Value>) -> Result<Contributes, String> {
        let Some(raw) = raw else {
            return Ok(Contributes::default());
        };
        let mut contributes: Contributes =
            serde_json::from_value(raw.clone()).map_err(|error| format!("contributes: {error}"))?;
        contributes.check()?;
        let tools = contributes.tools.clone();
        for action in &mut contributes.actions {
            if let Some(input) = &action.input {
                let resolved = resolve_input(input, &tools).map_err(|error| {
                    format!("contributes.actions {}: input: {error}", action.id)
                })?;
                validate_schema(&resolved, 0).map_err(|error| {
                    format!("contributes.actions {}: input: {error}", action.id)
                })?;
                action.input = Some(resolved);
            }
        }
        Ok(contributes)
    }

    fn check(&self) -> Result<(), String> {
        let mut ids = BTreeSet::new();
        let mut unique = |kind: &str, id: &str| {
            if !valid_contribution_id(id) {
                return Err(format!(
                    "contributes.{kind} {id:?}: an id matches [a-z0-9][a-z0-9_-]{{0,63}}"
                ));
            }
            if !ids.insert(id.to_owned()) {
                return Err(format!(
                    "contributes.{kind} {id:?}: page, slot and command ids are unique"
                ));
            }
            Ok(())
        };
        let mut seen_routes: Vec<&str> = Vec::new();
        for page in &self.pages {
            unique("pages", &page.id)?;
            check_route(&page.route)
                .map_err(|error| format!("contributes.pages {}: route: {error}", page.id))?;
            if let Some(other) = seen_routes
                .iter()
                .copied()
                .find(|existing| routes_conflict(existing, &page.route))
            {
                return Err(format!(
                    "contributes.pages {}: route {:?} overlaps with {:?}",
                    page.id, page.route, other
                ));
            }
            seen_routes.push(&page.route);
            check_title(&page.title).map_err(|e| format!("contributes.pages {}: {e}", page.id))?;
            check_renderer(page.render.as_deref())
                .map_err(|e| format!("contributes.pages {}: {e}", page.id))?;
        }
        for slot in &self.slots {
            unique("slots", &slot.id)?;
            let at = |e: String| format!("contributes.slots {}: {e}", slot.id);
            let parsed = Slot::parse(&slot.slot).map_err(at)?;
            if slot.right < parsed.spec.min_right {
                return Err(at(format!(
                    "slot {} needs at least the {} right",
                    parsed.spec.name,
                    parsed.spec.min_right.as_str()
                )));
            }
            match parsed.spec.kind {
                SlotKind::Page => {
                    let page = slot
                        .page
                        .as_deref()
                        .ok_or_else(|| at(format!("slot {} opens a page: name it", slot.slot)))?;
                    if !self.pages.iter().any(|p| p.id == page) {
                        return Err(at(format!("page {page:?} is not in contributes.pages")));
                    }
                    if slot.render.is_some() {
                        return Err(at("a slot that opens a page renders the page".to_owned()));
                    }
                }
                SlotKind::Render => {
                    if slot.page.is_some() {
                        return Err(at(format!("slot {} renders in place", slot.slot)));
                    }
                    check_renderer(slot.render.as_deref()).map_err(at)?;
                }
                SlotKind::Command => {
                    return Err(at(
                        "commands are declared in contributes.commands".to_owned()
                    ));
                }
            }
            if !slot.paths.is_empty() && parsed.spec.name != "entity.view" {
                return Err(at(format!("slot {} takes no paths", parsed.spec.name)));
            }
            if slot.paths.len() > MAX_VIEW_PATHS {
                return Err(at(format!("at most {MAX_VIEW_PATHS} paths")));
            }
            for pattern in &slot.paths {
                valid_glob(pattern).map_err(|e| at(format!("path {pattern:?}: {e}")))?;
            }
            if let Some(title) = &slot.title {
                check_title(title).map_err(at)?;
            }
            if let Some(icon) = &slot.icon {
                check_icon(icon).map_err(at)?;
            }
            if let Some(badge) = &slot.badge
                && !valid_key(badge)
            {
                return Err(at(format!(
                    "badge {badge:?}: a key matches [a-z0-9_]{{1,32}}"
                )));
            }
        }
        for page in &self.pages {
            if !self
                .slots
                .iter()
                .any(|s| s.page.as_deref() == Some(&page.id))
            {
                return Err(format!(
                    "contributes.pages {}: no slot contribution opens it",
                    page.id
                ));
            }
        }
        let mut actions = BTreeSet::new();
        for action in &self.actions {
            let at = |e: String| format!("contributes.actions {}: {e}", action.id);
            if !valid_action_id(&action.id) {
                return Err(at("an action id matches [a-z0-9._-]{1,64}".to_owned()));
            }
            if !actions.insert(action.id.as_str()) {
                return Err(at("declared twice".to_owned()));
            }
            if action.right == Right::Read {
                return Err(at(
                    "actions change data: their right is participate, write or admin".to_owned(),
                ));
            }
            for id in &action.invalidates {
                if !self.renders(id) {
                    return Err(at(format!(
                        "invalidates {id:?}, which is not a page or a rendering slot contribution"
                    )));
                }
            }
            for pattern in &action.events {
                if !valid_event_pattern(pattern) {
                    return Err(at(format!("event pattern {pattern:?}")));
                }
            }
        }
        for command in &self.commands {
            unique("commands", &command.id)?;
            let at = |e: String| format!("contributes.commands {}: {e}", command.id);
            check_title(&command.title).map_err(at)?;
            if let Some(icon) = &command.icon {
                check_icon(icon).map_err(at)?;
            }
            let action = self
                .action(&command.action)
                .ok_or_else(|| at(format!("action {:?} is not declared", command.action)))?;
            if command.right.is_some_and(|right| right < action.right) {
                return Err(at(format!(
                    "its action needs the {} right",
                    action.right.as_str()
                )));
            }
        }
        let mut tool_names = BTreeSet::new();
        for (index, tool) in self.tools.iter().enumerate() {
            let Some(obj) = tool.as_object() else {
                return Err(format!(
                    "contributes.tools[{index}]: expected a JSON object"
                ));
            };
            let Some(name) = obj.get("name").and_then(Value::as_str) else {
                return Err(format!("contributes.tools[{index}]: missing string name"));
            };
            let at = |e: String| format!("contributes.tools {name}: {e}");
            if !valid_contribution_id(name) {
                return Err(at("a tool name matches [a-z0-9][a-z0-9_-]{0,63}".to_owned()));
            }
            if !tool_names.insert(name) {
                return Err(at("declared twice".to_owned()));
            }
            if let Some(access) = obj.get("access") {
                match access.as_str() {
                    Some("read" | "participate" | "write") => {}
                    _ => {
                        return Err(at(format!(
                            "access {access} must be \"read\", \"participate\" or \"write\""
                        )));
                    }
                }
            }
            if obj.get("readOnly").is_some_and(|flag| !flag.is_boolean()) {
                return Err(at("readOnly is true or false".to_owned()));
            }
            if let Some(allow) = obj.get("allow") {
                let names = allow
                    .as_array()
                    .is_some_and(|names| !names.is_empty() && names.iter().all(Value::is_string));
                if !names {
                    return Err(at("allow is a list of permission names".to_owned()));
                }
            }
            if let Some(input) = obj.get("input") {
                validate_schema(input, 0).map_err(|e| at(format!("input: {e}")))?;
            }
            if let Some(output) = obj.get("output") {
                validate_schema(output, 0).map_err(|e| at(format!("output: {e}")))?;
            }
        }
        Ok(())
    }

    /// Whether `id` is a page or a slot contribution that renders.
    fn renders(&self, id: &str) -> bool {
        self.pages.iter().any(|p| p.id == id) || self.slots.iter().any(|s| s.id == id)
    }

    /// The declared action `id`.
    pub fn action(&self, id: &str) -> Option<&ActionDecl> {
        self.actions.iter().find(|a| a.id == id)
    }

    /// The declared tool `name`.
    pub fn tool(&self, name: &str) -> Option<&Value> {
        self.tools.iter().find(|t| t["name"] == name)
    }

    /// Whether a tool changes nothing: its `access` is `read`, or it says `readOnly` because
    /// only some people may see what it reads. The forge runs either without letting it write.
    pub fn tool_reads_only(tool: &Value) -> bool {
        tool["access"] == "read" || tool["readOnly"] == true
    }

    /// What a tool's manifest entry lists in `allow`: permissions that each do as well as its
    /// `access`.
    pub fn tool_allow(tool: &Value) -> Vec<String> {
        let names = tool["allow"].as_array().into_iter().flatten();
        names
            .filter_map(|name| name.as_str().map(str::to_owned))
            .collect()
    }

    /// Every entry's `allow`, with where it is.
    pub(crate) fn allowed(&self) -> Vec<(String, Vec<String>)> {
        let slots = self
            .slots
            .iter()
            .map(|s| (format!("slots {}", s.id), s.allow.clone()));
        let actions = self
            .actions
            .iter()
            .map(|a| (format!("actions {}", a.id), a.allow.clone()));
        let tools = self
            .tools
            .iter()
            .map(|t| (format!("tools {}", t["name"]), Self::tool_allow(t)));
        slots.chain(actions).chain(tools).collect()
    }

    /// The right needed to see `command`.
    pub fn command_right(&self, command: &Command) -> Right {
        let action = self
            .action(&command.action)
            .map_or(Right::Write, |a| a.right);
        command.right.map_or(action, |right| right.max(action))
    }

    /// Permissions that each do as well as [`Self::command_right`]: its action's.
    pub fn command_allow(&self, command: &Command) -> &[String] {
        self.action(&command.action).map_or(&[], |a| &a.allow)
    }

    /// What `render` of the contribution `id` renders: a page by its id (or a slot
    /// contribution that opens it), or a slot contribution that renders in place.
    pub fn render_target(&self, id: &str) -> Option<RenderTarget> {
        let page_target = |page: &Page| {
            let opening: Vec<&SlotContribution> = self
                .slots
                .iter()
                .filter(|s| s.page.as_deref() == Some(&page.id))
                .collect();
            let first = opening.first()?;
            let least = opening.iter().map(|s| s.right).min().unwrap_or(Right::Read);
            Some(RenderTarget {
                contribution: page.id.clone(),
                slot: first.slot.clone(),
                renderer: page.render.clone().unwrap_or_else(|| page.id.clone()),
                right: least,
                allow: opening.iter().flat_map(|s| s.allow.clone()).collect(),
                route: Some(page.route.clone()),
            })
        };
        if let Some(page) = self.pages.iter().find(|p| p.id == id) {
            return page_target(page);
        }
        let slot = self.slots.iter().find(|s| s.id == id)?;
        if let Some(page) = &slot.page {
            let page = self.pages.iter().find(|p| &p.id == page)?;
            let mut target = page_target(page)?;
            target.slot = slot.slot.clone();
            target.right = slot.right;
            target.allow.clone_from(&slot.allow);
            return Some(target);
        }
        Some(RenderTarget {
            contribution: slot.id.clone(),
            slot: slot.slot.clone(),
            renderer: slot.render.clone().unwrap_or_else(|| slot.id.clone()),
            right: slot.right,
            allow: slot.allow.clone(),
            route: None,
        })
    }

    /// Whether any slot contribution declares a badge.
    pub fn has_badges(&self) -> bool {
        self.slots.iter().any(|s| s.badge.is_some())
    }

    /// The contribution ids `invalidate` may name: pages and slot contributions.
    pub fn contribution_ids(&self) -> impl Iterator<Item = &str> {
        self.pages
            .iter()
            .map(|p| p.id.as_str())
            .chain(self.slots.iter().map(|s| s.id.as_str()))
    }
}

/// Resolves an action's `input`: a schema, or a `$ref` to a declared tool's input.
fn resolve_input(input: &Value, tools: &[Value]) -> Result<Value, String> {
    let Some(reference) = input.get("$ref") else {
        if !input.is_object() {
            return Err("a JSON Schema object".to_owned());
        }
        return Ok(input.clone());
    };
    let tool = reference
        .as_str()
        .and_then(|r| r.strip_prefix("#/tools/"))
        .and_then(|r| r.strip_suffix("/input"))
        .ok_or_else(|| format!("$ref {reference} is not #/tools/<tool>/input"))?;
    tools
        .iter()
        .find(|t| t["name"] == tool)
        .and_then(|t| t.get("input"))
        .cloned()
        .ok_or_else(|| format!("$ref names tool {tool:?}, which declares no input"))
}

pub(crate) fn valid_contribution_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= 64
        && (bytes[0].is_ascii_lowercase() || bytes[0].is_ascii_digit())
        && bytes
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'))
}

/// Whether `id` is an action id, `[a-z0-9._-]{1,64}`, as `tartan-ui` action references are.
pub fn valid_action_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_' | b'-')
        })
}

fn valid_key(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= 32
        && key
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

fn valid_entity_kind(kind: &str) -> bool {
    let bytes = kind.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= 32
        && bytes[0].is_ascii_lowercase()
        && bytes
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'))
}

fn valid_glob(pattern: &str) -> Result<(), String> {
    if pattern.is_empty() || pattern.len() > 128 {
        return Err("1 to 128 characters".to_owned());
    }
    if pattern.starts_with('/') || pattern.split('/').any(|part| part == "..") {
        return Err("relative to the repository root, without ..".to_owned());
    }
    if !pattern
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"._-*?/[]!".contains(&b))
    {
        return Err("letters, digits, . _ - / and the glob characters * ? [ ] !".to_owned());
    }
    glob::Pattern::new(pattern)
        .map(|_| ())
        .map_err(|error| error.to_string())
}

/// Whether `path` matches the glob `pattern` of a `file.renderer` or an `entity.view`: `*` stays within a directory and
/// `**` crosses them; a pattern without `/` matches the file name in any directory.
pub fn glob_matches(pattern: &str, path: &str) -> bool {
    let Ok(compiled) = glob::Pattern::new(pattern) else {
        return false;
    };
    let options = glob::MatchOptions {
        case_sensitive: true,
        require_literal_separator: true,
        require_literal_leading_dot: false,
    };
    if pattern.contains('/') {
        compiled.matches_with(path, options)
    } else {
        let name = path.rsplit('/').next().unwrap_or(path);
        compiled.matches_with(name, options)
    }
}

fn check_title(title: &str) -> Result<(), String> {
    if title.trim().is_empty() || title.chars().count() > 64 {
        return Err(format!("title {title:?}: 1 to 64 characters"));
    }
    Ok(())
}

fn check_icon(icon: &str) -> Result<(), String> {
    let ok = !icon.is_empty()
        && icon.len() <= 32
        && icon
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if ok {
        Ok(())
    } else {
        Err(format!("icon {icon:?}: a name matches [a-z0-9-]{{1,32}}"))
    }
}

fn check_renderer(render: Option<&str>) -> Result<(), String> {
    match render {
        Some(name) if !valid_contribution_id(name) => Err(format!(
            "render {name:?}: a renderer matches [a-z0-9][a-z0-9_-]{{0,63}}"
        )),
        _ => Ok(()),
    }
}

fn valid_event_pattern(pattern: &str) -> bool {
    !pattern.is_empty()
        && pattern.len() <= 200
        && pattern.split('.').all(|token| {
            !token.is_empty()
                && (token == "*"
                    || token.bytes().all(|b| {
                        b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-')
                    }))
        })
}

/// A route segment: a literal, a parameter, or the last, optional parameter.
#[derive(Debug, PartialEq, Eq)]
enum Segment<'a> {
    Literal(&'a str),
    Param(&'a str),
    Optional(&'a str),
}

fn segments(route: &str) -> Vec<Segment<'_>> {
    if route.is_empty() {
        return Vec::new();
    }
    route
        .split('/')
        .map(|part| match part.strip_prefix(':') {
            Some(name) => match name.strip_suffix('?') {
                Some(name) => Segment::Optional(name),
                None => Segment::Param(name),
            },
            None => Segment::Literal(part),
        })
        .collect()
}

/// Checks a page route: at most 8 segments of `[a-z0-9_-]`, `:name` or a last `:name?`, with
/// parameter names `[a-z][a-z0-9_]{0,31}` used once.
fn check_route(route: &str) -> Result<(), String> {
    if route.starts_with('/') || route.ends_with('/') || route.contains("//") {
        return Err(format!(
            "{route:?}: segments separated by single /, no leading or trailing /"
        ));
    }
    let parts = segments(route);
    if parts.len() > 8 {
        return Err(format!("{route:?}: at most 8 segments"));
    }
    let mut names = BTreeSet::new();
    for (index, part) in parts.iter().enumerate() {
        match part {
            Segment::Literal(literal) => {
                if !valid_contribution_id(literal) {
                    return Err(format!("{route:?}: segment {literal:?}"));
                }
            }
            Segment::Param(name) | Segment::Optional(name) => {
                let bytes = name.as_bytes();
                let ok = !bytes.is_empty()
                    && bytes.len() <= 32
                    && bytes[0].is_ascii_lowercase()
                    && valid_key(name);
                if !ok {
                    return Err(format!("{route:?}: parameter {name:?}"));
                }
                if !names.insert(*name) {
                    return Err(format!("{route:?}: parameter {name:?} twice"));
                }
                if matches!(part, Segment::Optional(_)) && index + 1 != parts.len() {
                    return Err(format!(
                        "{route:?}: only the last parameter may be optional"
                    ));
                }
            }
        }
    }
    Ok(())
}

/// Expands a route into the concrete segment patterns it matches (two when the last segment
/// is optional, otherwise one). `None` represents a parameter wildcard.
fn route_patterns(route: &str) -> Vec<Vec<Option<&str>>> {
    let parts = segments(route);
    let mut base = Vec::with_capacity(parts.len());
    let mut has_optional = false;
    for part in parts {
        match part {
            Segment::Literal(literal) => base.push(Some(literal)),
            Segment::Param(_) => base.push(None),
            Segment::Optional(_) => has_optional = true,
        }
    }
    if has_optional {
        let mut with_param = base.clone();
        with_param.push(None);
        vec![base, with_param]
    } else {
        vec![base]
    }
}

/// Whether two page routes can match the same path with equal literal specificity, making
/// route dispatch ambiguous (e.g. `boards` vs `boards/:board?`, `""` vs `:board?`,
/// `boards/:a` vs `boards/:b?`, or `a/:x` vs `:y/b`). A strictly more literal route such as
/// `new` beside `:number` is allowed because literal segments take precedence when matching.
fn routes_conflict(a: &str, b: &str) -> bool {
    let left_patterns = route_patterns(a);
    let right_patterns = route_patterns(b);
    for left in &left_patterns {
        for right in &right_patterns {
            if left.len() != right.len() {
                continue;
            }
            let overlaps = left
                .iter()
                .zip(right.iter())
                .all(|(l, r)| l.is_none() || r.is_none() || l == r);
            if !overlaps {
                continue;
            }
            let left_literals = left.iter().filter(|seg| seg.is_some()).count();
            let right_literals = right.iter().filter(|seg| seg.is_some()).count();
            if left_literals == right_literals {
                return true;
            }
        }
    }
    false
}

/// Matches `path` (below the extension's base, without leading `/`) against the route
/// `pattern`, giving its parameters in declaration order; `None` when it does not match.
pub fn match_route(pattern: &str, path: &str) -> Option<Vec<(String, String)>> {
    let pattern = segments(pattern);
    let path: Vec<&str> = if path.is_empty() {
        Vec::new()
    } else {
        path.split('/').collect()
    };
    let mut params = Vec::new();
    let mut index = 0;
    for part in &pattern {
        let value = path.get(index).copied();
        match (part, value) {
            (Segment::Literal(literal), Some(value)) if *literal == value => {}
            (Segment::Param(name) | Segment::Optional(name), Some(value))
                if !value.is_empty() && value.len() <= 256 =>
            {
                params.push(((*name).to_owned(), value.to_owned()));
            }
            (Segment::Optional(_), None) => {}
            _ => return None,
        }
        index += 1;
    }
    (path.len() <= index).then_some(params)
}

/// Maximum compiled regex size (in bytes) for JSON Schema `pattern` validation.
const SCHEMA_REGEX_SIZE_LIMIT: usize = 1 << 20;

fn is_known_type(kind: &str) -> bool {
    matches!(
        kind,
        "object" | "array" | "string" | "boolean" | "null" | "number" | "integer"
    )
}

fn compile_schema_pattern(pattern: &str) -> Result<regex::Regex, String> {
    regex::RegexBuilder::new(pattern)
        .size_limit(SCHEMA_REGEX_SIZE_LIMIT)
        .build()
        .map_err(|error| format!("invalid pattern {pattern:?}: {error}"))
}

/// Validates a JSON Schema object declared in a manifest (`tools[].input`, `tools[].output`,
/// or `actions[].input`).
pub(crate) fn validate_schema(schema: &Value, depth: usize) -> Result<(), String> {
    if depth > 32 {
        return Err("schema nested too deeply".to_owned());
    }
    let Some(obj) = schema.as_object() else {
        return Err("a JSON Schema object".to_owned());
    };
    if let Some(types) = obj.get("type") {
        match types {
            Value::String(t) => {
                if !is_known_type(t) {
                    return Err(format!("unknown schema type {t:?}"));
                }
            }
            Value::Array(ts) => {
                if ts.is_empty() {
                    return Err("schema type array must not be empty".to_owned());
                }
                for item in ts {
                    let Some(t) = item.as_str() else {
                        return Err("schema type entries must be strings".to_owned());
                    };
                    if !is_known_type(t) {
                        return Err(format!("unknown schema type {t:?}"));
                    }
                }
            }
            _ => return Err("schema type must be a string or array of strings".to_owned()),
        }
    }
    if let Some(pattern) = obj.get("pattern") {
        let Some(pat) = pattern.as_str() else {
            return Err("pattern must be a string".to_owned());
        };
        compile_schema_pattern(pat)?;
    }
    if let Some(options) = obj.get("enum") {
        match options.as_array() {
            Some(arr) if !arr.is_empty() => {}
            _ => return Err("enum must be a non-empty array".to_owned()),
        }
    }
    for (min_k, max_k) in [
        ("minLength", "maxLength"),
        ("minItems", "maxItems"),
        ("minProperties", "maxProperties"),
    ] {
        let min_v = match obj.get(min_k) {
            Some(v) => Some(
                v.as_u64()
                    .ok_or_else(|| format!("{min_k} must be a non-negative integer"))?,
            ),
            None => None,
        };
        let max_v = match obj.get(max_k) {
            Some(v) => Some(
                v.as_u64()
                    .ok_or_else(|| format!("{max_k} must be a non-negative integer"))?,
            ),
            None => None,
        };
        if let (Some(min), Some(max)) = (min_v, max_v)
            && min > max
        {
            return Err(format!("{min_k} ({min}) exceeds {max_k} ({max})"));
        }
    }
    let min_num = match obj.get("minimum") {
        Some(v) => Some(
            v.as_f64()
                .ok_or_else(|| "minimum must be a number".to_owned())?,
        ),
        None => None,
    };
    let max_num = match obj.get("maximum") {
        Some(v) => Some(
            v.as_f64()
                .ok_or_else(|| "maximum must be a number".to_owned())?,
        ),
        None => None,
    };
    if let (Some(min), Some(max)) = (min_num, max_num)
        && min > max
    {
        return Err(format!("minimum ({min}) exceeds maximum ({max})"));
    }
    if let Some(required) = obj.get("required") {
        let Some(arr) = required.as_array() else {
            return Err("required must be an array of strings".to_owned());
        };
        if !arr.iter().all(Value::is_string) {
            return Err("required must be an array of strings".to_owned());
        }
    }
    if let Some(properties) = obj.get("properties") {
        let Some(map) = properties.as_object() else {
            return Err("properties must be an object".to_owned());
        };
        for (key, prop) in map {
            validate_schema(prop, depth + 1).map_err(|e| format!("properties.{key}: {e}"))?;
        }
    }
    if let Some(additional) = obj.get("additionalProperties") {
        match additional {
            Value::Bool(_) => {}
            Value::Object(_) => validate_schema(additional, depth + 1)
                .map_err(|e| format!("additionalProperties: {e}"))?,
            _ => return Err("additionalProperties must be a boolean or schema object".to_owned()),
        }
    }
    if let Some(items) = obj.get("items") {
        validate_schema(items, depth + 1).map_err(|e| format!("items: {e}"))?;
    }
    Ok(())
}

/// Checks `payload` against the keywords of `schema` this host understands: `type`, `enum`,
/// `const`, `required`, `properties`, `additionalProperties`, `minProperties`, `maxProperties`,
/// `items`, `minItems`, `maxItems`, `minLength`, `maxLength`, `pattern`, `minimum` and `maximum`.
/// Unknown `type` keywords are refused; the error names the first offending path.
pub fn check_input(schema: &Value, payload: &Value) -> Result<(), String> {
    check_at(schema, payload, "payload", 0)
}

fn check_at(schema: &Value, value: &Value, at: &str, depth: usize) -> Result<(), String> {
    if depth > 32 {
        return Err(format!("{at}: nested too deeply"));
    }
    let Some(schema) = schema.as_object() else {
        return Ok(());
    };
    if let Some(types) = schema.get("type") {
        let allowed: Vec<&str> = match types {
            Value::String(t) => vec![t.as_str()],
            Value::Array(ts) => {
                if ts.is_empty() {
                    return Err(format!("{at}: invalid empty schema type list"));
                }
                let mut out = Vec::with_capacity(ts.len());
                for item in ts {
                    let Some(t) = item.as_str() else {
                        return Err(format!("{at}: invalid schema type entry"));
                    };
                    out.push(t);
                }
                out
            }
            _ => return Err(format!("{at}: invalid schema type")),
        };
        for t in &allowed {
            if !is_known_type(t) {
                return Err(format!("{at}: unknown schema type {t:?}"));
            }
        }
        if !allowed.iter().any(|t| type_matches(t, value)) {
            return Err(format!("{at}: expected {}", allowed.join(" or ")));
        }
    }
    if let Some(options) = schema.get("enum").and_then(Value::as_array)
        && !options.contains(value)
    {
        return Err(format!(
            "{at}: not one of {}",
            Value::Array(options.clone())
        ));
    }
    if let Some(constant) = schema.get("const")
        && constant != value
    {
        return Err(format!("{at}: must be {constant}"));
    }
    match value {
        Value::String(text) => {
            let length = text.chars().count() as u64;
            if let Some(min) = schema.get("minLength").and_then(Value::as_u64)
                && length < min
            {
                return Err(format!("{at}: shorter than {min}"));
            }
            if let Some(max) = schema.get("maxLength").and_then(Value::as_u64)
                && length > max
            {
                return Err(format!("{at}: longer than {max}"));
            }
            if let Some(pat) = schema.get("pattern").and_then(Value::as_str) {
                let re = compile_schema_pattern(pat).map_err(|e| format!("{at}: {e}"))?;
                if !re.is_match(text) {
                    return Err(format!("{at}: does not match pattern {pat:?}"));
                }
            }
        }
        Value::Number(number) => {
            let number = number.as_f64().unwrap_or_default();
            if let Some(min) = schema.get("minimum").and_then(Value::as_f64)
                && number < min
            {
                return Err(format!("{at}: below {min}"));
            }
            if let Some(max) = schema.get("maximum").and_then(Value::as_f64)
                && number > max
            {
                return Err(format!("{at}: above {max}"));
            }
        }
        Value::Object(map) => {
            let count = map.len() as u64;
            if let Some(min) = schema.get("minProperties").and_then(Value::as_u64)
                && count < min
            {
                return Err(format!("{at}: fewer than {min} properties"));
            }
            if let Some(max) = schema.get("maxProperties").and_then(Value::as_u64)
                && count > max
            {
                return Err(format!("{at}: more than {max} properties"));
            }
            let properties = schema.get("properties").and_then(Value::as_object);
            for key in schema
                .get("required")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                if !map.contains_key(key) {
                    return Err(format!("{at}: {key} is required"));
                }
            }
            for (key, item) in map {
                match properties.and_then(|p| p.get(key)) {
                    Some(property) => check_at(property, item, &format!("{at}.{key}"), depth + 1)?,
                    None => match schema.get("additionalProperties") {
                        Some(Value::Bool(false)) => {
                            return Err(format!("{at}: {key} is not allowed"));
                        }
                        Some(extra @ Value::Object(_)) => {
                            check_at(extra, item, &format!("{at}.{key}"), depth + 1)?
                        }
                        _ => {}
                    },
                }
            }
        }
        Value::Array(items) => {
            let count = items.len() as u64;
            if let Some(min) = schema.get("minItems").and_then(Value::as_u64)
                && count < min
            {
                return Err(format!("{at}: fewer than {min} items"));
            }
            if let Some(max) = schema.get("maxItems").and_then(Value::as_u64)
                && count > max
            {
                return Err(format!("{at}: more than {max} items"));
            }
            if let Some(item_schema) = schema.get("items") {
                for (index, item) in items.iter().enumerate() {
                    check_at(item_schema, item, &format!("{at}[{index}]"), depth + 1)?;
                }
            }
        }
        _ => {}
    }
    Ok(())
}

fn type_matches(kind: &str, value: &Value) -> bool {
    match kind {
        "object" => value.is_object(),
        "array" => value.is_array(),
        "string" => value.is_string(),
        "boolean" => value.is_boolean(),
        "null" => value.is_null(),
        "number" => value.is_number(),
        "integer" => {
            value.is_i64() || value.is_u64() || value.as_f64().is_some_and(|n| n.fract() == 0.0)
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn open_issue_transfer_matches_the_import_schema() {
        let manifest: Value =
            serde_json::from_str(include_str!("../../../extensions/issues/tartan.json"))
                .expect("issues manifest");
        let import = manifest["contributes"]["tools"]
            .as_array()
            .expect("tools array")
            .iter()
            .find(|tool| tool["name"] == "import")
            .expect("import declaration");
        // Shape produced by Issues export_json for an open issue, after
        // move_item removes number and adds movedFrom.
        let input = json!({"source": "tartan", "issues": [{
            "movedFrom": "#1", "state": "open", "title": "Issue 1",
            "body": "body", "author": {"kind": "user", "id": "usr_dev"},
            "createdAt": 1700000000000_i64, "updatedAt": 1762128000000_i64,
            "closedAt": null, "properties": {}, "comments": []
        }]});
        check_input(&import["input"], &input).expect("open issue transfer");
    }

    fn good() -> Value {
        json!({
            "pages": [{"id": "board", "route": "boards/:board?", "title": "Boards", "render": "board"}],
            "slots": [
                {"slot": "repo.tab", "id": "boards", "page": "board", "icon": "board",
                 "badge": "open_count", "right": "read"},
                {"slot": "entity.panel:issue", "id": "issue-board", "render": "issue_panel"},
                {"slot": "file.renderer:docs/**/*.md", "id": "docs"},
            ],
            "actions": [{"id": "move", "right": "write", "input": {"$ref": "#/tools/move/input"},
                         "invalidates": ["board", "issue-board"],
                         "events": ["x.issues.*.issue.updated"]},
                        {"id": "create"}],
            "commands": [{"id": "new-issue", "title": "New issue", "action": "create", "right": "write"}],
            "tools": [{"name": "move", "access": "write",
                       "input": {"type": "object", "required": ["number"],
                                 "additionalProperties": false,
                                 "properties": {"number": {"type": "integer", "minimum": 1},
                                                "column": {"type": "string"}}}}],
        })
    }

    fn with(mut base: Value, path: &[&str], value: Value) -> Value {
        let mut at = &mut base;
        for key in &path[..path.len() - 1] {
            at = match key.parse::<usize>() {
                Ok(index) => &mut at[index],
                Err(_) => &mut at[*key],
            };
        }
        let last = path[path.len() - 1];
        match last.parse::<usize>() {
            Ok(index) => at[index] = value,
            Err(_) => at[last] = value,
        }
        base
    }

    #[test]
    fn a_full_declaration_parses_and_resolves_refs() {
        let parsed = Contributes::parse(Some(&good())).expect("valid");
        assert_eq!(parsed.pages.len(), 1);
        let input = parsed
            .action("move")
            .and_then(|a| a.input.clone())
            .expect("input");
        assert_eq!(input["required"], json!(["number"]));
        assert_eq!(parsed.action("create").map(|a| a.right), Some(Right::Write));
        let tab = parsed.render_target("boards").expect("tab");
        assert_eq!(tab.contribution, "board");
        assert_eq!(tab.renderer, "board");
        assert_eq!(tab.slot, "repo.tab");
        let page = parsed.render_target("board").expect("page");
        assert_eq!(page.route.as_deref(), Some("boards/:board?"));
        let panel = parsed.render_target("issue-board").expect("panel");
        assert_eq!(panel.renderer, "issue_panel");
        assert_eq!(panel.slot, "entity.panel:issue");
        assert_eq!(
            parsed.render_target("docs").map(|t| t.renderer),
            Some("docs".into())
        );
        assert!(parsed.render_target("nothing").is_none());
        assert!(parsed.has_badges());
        assert_eq!(Contributes::parse(None), Ok(Contributes::default()));
    }

    #[test]
    fn a_view_of_an_entity_names_the_paths_it_is_for() {
        let view = with(
            with(good(), &["slots", "1", "slot"], json!("entity.view:pull")),
            &["slots", "1", "paths"],
            json!(["**/openspec/changes/**"]),
        );
        let parsed = Contributes::parse(Some(&view)).expect("valid");
        assert_eq!(parsed.slots[1].paths, ["**/openspec/changes/**"]);
        let every = with(good(), &["slots", "1", "slot"], json!("entity.view:pull"));
        assert!(Contributes::parse(Some(&every)).is_ok());
        for path in [
            "openspec/changes/a/proposal.md",
            "projects/tartan/openspec/changes/a/specs/b/spec.md",
        ] {
            assert!(glob_matches(&parsed.slots[1].paths[0], path), "{path}");
        }
        assert!(!glob_matches(
            &parsed.slots[1].paths[0],
            "openspec/specs/a/spec.md"
        ));
    }

    #[test]
    fn each_bad_declaration_is_refused() {
        let cases: Vec<(&str, Value)> = vec![
            (
                "unknown slot",
                with(good(), &["slots", "0", "slot"], json!("repo.tabs")),
            ),
            (
                "parameter on a plain slot",
                with(good(), &["slots", "0", "slot"], json!("repo.tab:x")),
            ),
            (
                "missing parameter",
                with(good(), &["slots", "1", "slot"], json!("entity.panel")),
            ),
            (
                "bad entity kind",
                with(good(), &["slots", "1", "slot"], json!("entity.panel:Issue")),
            ),
            (
                "escaping glob",
                with(good(), &["slots", "2", "slot"], json!("file.renderer:../x")),
            ),
            (
                "paths on a slot that isn't a view",
                with(good(), &["slots", "1", "paths"], json!(["docs/**"])),
            ),
            (
                "view without a kind",
                with(good(), &["slots", "1", "slot"], json!("entity.view")),
            ),
            (
                "view with an escaping path",
                with(
                    with(good(), &["slots", "1", "slot"], json!("entity.view:pull")),
                    &["slots", "1", "paths"],
                    json!(["../x"]),
                ),
            ),
            (
                "view with too many paths",
                with(
                    with(good(), &["slots", "1", "slot"], json!("entity.view:pull")),
                    &["slots", "1", "paths"],
                    json!(vec!["docs/**"; 17]),
                ),
            ),
            (
                "missing page",
                with(good(), &["slots", "0", "page"], json!("nope")),
            ),
            (
                "page slot without page",
                with(good(), &["slots", "0", "page"], Value::Null),
            ),
            (
                "render slot with page",
                with(good(), &["slots", "1", "page"], json!("board")),
            ),
            (
                "duplicate id",
                with(good(), &["slots", "1", "id"], json!("boards")),
            ),
            (
                "page and slot share an id",
                with(good(), &["slots", "1", "id"], json!("board")),
            ),
            (
                "bad id",
                with(good(), &["slots", "1", "id"], json!("Issue Board")),
            ),
            (
                "bad right",
                with(good(), &["slots", "0", "right"], json!("owner")),
            ),
            (
                "settings below admin",
                with(good(), &["slots", "1", "slot"], json!("settings.repo")),
            ),
            (
                "command as a slot",
                with(good(), &["slots", "1", "slot"], json!("command")),
            ),
            (
                "route with a leading slash",
                with(good(), &["pages", "0", "route"], json!("/boards")),
            ),
            (
                "optional not last",
                with(good(), &["pages", "0", "route"], json!("b/:x?/c")),
            ),
            (
                "route parameter twice",
                with(good(), &["pages", "0", "route"], json!(":a/:a")),
            ),
            (
                "bad route segment",
                with(good(), &["pages", "0", "route"], json!("Boards")),
            ),
            (
                "read action",
                with(good(), &["actions", "0", "right"], json!("read")),
            ),
            (
                "action twice",
                with(good(), &["actions", "1", "id"], json!("move")),
            ),
            (
                "unresolved ref",
                with(
                    good(),
                    &["actions", "0", "input"],
                    json!({"$ref": "#/tools/nope/input"}),
                ),
            ),
            (
                "invalidates nothing",
                with(good(), &["actions", "0", "invalidates"], json!(["x"])),
            ),
            (
                "bad event pattern",
                with(good(), &["actions", "0", "events"], json!(["X.Y"])),
            ),
            (
                "command action missing",
                with(good(), &["commands", "0", "action"], json!("nope")),
            ),
            (
                "command below its action",
                with(good(), &["commands", "0", "right"], json!("read")),
            ),
            (
                "unknown field (role)",
                with(good(), &["slots", "0", "role"], json!(20)),
            ),
            (
                "bad badge",
                with(good(), &["slots", "0", "badge"], json!("Open Count")),
            ),
            (
                "bad icon",
                with(good(), &["slots", "0", "icon"], json!("<svg>")),
            ),
            (
                "empty title",
                with(good(), &["pages", "0", "title"], json!(" ")),
            ),
        ];
        for (name, contributes) in cases {
            assert!(
                Contributes::parse(Some(&contributes)).is_err(),
                "{name} should be refused"
            );
        }
        let orphan = json!({"pages": [{"id": "p", "route": "", "title": "P"}]});
        assert!(
            Contributes::parse(Some(&orphan)).is_err(),
            "a page no slot opens"
        );
    }

    #[test]
    fn routes_match_with_parameters() {
        assert_eq!(match_route("boards/:board?", "boards"), Some(vec![]));
        assert_eq!(
            match_route("boards/:board?", "boards/triage"),
            Some(vec![("board".into(), "triage".into())])
        );
        assert_eq!(match_route("boards/:board?", "boards/a/b"), None);
        assert_eq!(match_route("boards/:board?", "issues"), None);
        assert_eq!(match_route("", ""), Some(vec![]));
        assert_eq!(match_route("", "x"), None);
        assert_eq!(match_route("i/:n", "i"), None);
    }

    #[test]
    fn globs_match_paths() {
        assert!(glob_matches("*.md", "README.md"));
        assert!(glob_matches("*.md", "docs/guide.md"));
        assert!(glob_matches("docs/**/*.md", "docs/a/b/c.md"));
        assert!(!glob_matches("docs/*.md", "docs/a/c.md"));
        assert!(!glob_matches("*.md", "README.txt"));
    }

    #[test]
    fn inputs_are_checked_structurally() {
        let schema = json!({"type": "object", "required": ["number"], "additionalProperties": false,
            "properties": {"number": {"type": "integer", "minimum": 1},
                           "state": {"enum": ["open", "closed"]},
                           "title": {"type": "string", "maxLength": 3}}});
        assert!(check_input(&schema, &json!({"number": 2, "state": "open"})).is_ok());
        for bad in [
            json!({}),
            json!({"number": 0}),
            json!({"number": "2"}),
            json!({"number": 2, "extra": true}),
            json!({"number": 2, "state": "gone"}),
            json!({"number": 2, "title": "long"}),
            json!([]),
        ] {
            assert!(check_input(&schema, &bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn every_catalogue_slot_parses() {
        for spec in SLOTS {
            let name = match spec.parameter {
                Some(SlotParameter::EntityKind) => format!("{}:issue", spec.name),
                Some(SlotParameter::FileGlob) => format!("{}:*.md", spec.name),
                None => spec.name.to_owned(),
            };
            assert!(Slot::parse(&name).is_ok(), "{name}");
        }
    }

    #[test]
    fn check_input_enforces_pattern_items_properties_and_known_types() {
        let schema = json!({
            "type": "object",
            "minProperties": 1,
            "maxProperties": 3,
            "properties": {
                "sha": {"type": "string", "pattern": "^[0-9a-f]{40}$"},
                "tags": {"type": "array", "minItems": 1, "maxItems": 2, "items": {"type": "string"}}
            }
        });
        assert!(check_input(&schema, &json!({"sha": "a".repeat(40), "tags": ["one"]})).is_ok());
        // Pattern mismatch
        assert!(check_input(&schema, &json!({"sha": "not-a-sha"})).is_err());
        // minItems / maxItems
        assert!(check_input(&schema, &json!({"tags": []})).is_err());
        assert!(check_input(&schema, &json!({"tags": ["a", "b", "c"]})).is_err());
        // minProperties / maxProperties
        assert!(check_input(&schema, &json!({})).is_err());
        assert!(check_input(&schema, &json!({"a": 1, "b": 2, "c": 3, "d": 4})).is_err());
        // Unknown type must be rejected, never silently accepted.
        assert!(check_input(&json!({"type": "strng"}), &json!("hello")).is_err());
        assert!(check_input(&json!({"type": ["string", "bogus"]}), &json!("hello")).is_err());
    }

    #[test]
    fn validates_tools_and_overlapping_route_shapes() {
        // Invalid tool name / access / schema
        assert!(
            Contributes::parse(Some(&with(
                good(),
                &["tools", "0", "name"],
                json!("Bad Tool")
            )))
            .is_err()
        );
        assert!(
            Contributes::parse(Some(&with(
                good(),
                &["tools", "0", "access"],
                json!("admin")
            )))
            .is_err()
        );
        assert!(
            Contributes::parse(Some(&with(
                good(),
                &["tools", "0", "input"],
                json!({"type": "bogus"})
            )))
            .is_err()
        );
        assert!(
            Contributes::parse(Some(&with(
                good(),
                &["tools", "0", "input"],
                json!({"type": "string", "pattern": "[unclosed"})
            )))
            .is_err()
        );
        // Duplicate tool names
        let dup_tools = json!({
            "tools": [
                {"name": "dup", "access": "read"},
                {"name": "dup", "access": "write"}
            ]
        });
        assert!(Contributes::parse(Some(&dup_tools)).is_err());

        // Overlapping route shapes
        for (r1, r2) in [
            ("boards", "boards/:board?"),
            ("", ":board?"),
            ("boards/:a", "boards/:b?"),
            (":a", ":b?"),
            ("a/:x", ":y/b"),
        ] {
            let overlapping = json!({
                "pages": [
                    {"id": "p1", "route": r1, "title": "One"},
                    {"id": "p2", "route": r2, "title": "Two"}
                ],
                "slots": [
                    {"slot": "repo.tab", "id": "s1", "page": "p1"},
                    {"slot": "repo.page", "id": "s2", "page": "p2"}
                ]
            });
            assert!(
                Contributes::parse(Some(&overlapping)).is_err(),
                "{r1:?} vs {r2:?} should conflict"
            );
        }

        // Literal route beside a single-parameter route is unambiguous (literal wins).
        let literal_and_param = json!({
            "pages": [
                {"id": "new", "route": "new", "title": "New"},
                {"id": "item", "route": ":number", "title": "Item"}
            ],
            "slots": [
                {"slot": "repo.page", "id": "s1", "page": "new"},
                {"slot": "repo.page", "id": "s2", "page": "item"}
            ]
        });
        assert!(Contributes::parse(Some(&literal_and_param)).is_ok());
    }
}
