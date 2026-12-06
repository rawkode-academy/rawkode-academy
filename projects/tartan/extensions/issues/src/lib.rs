//! `issues.tartan.rawkode.academy`: per-repository issues for Tartan, written in Rust and
//! run as a WebAssembly component. An issue may belong to a project: every
//! tool takes an optional `project`, the project's root path. The extension
//! cannot see the project graph; the kernel's JSON route resolves a project's
//! name to that path and refuses a project with the extension switched off.
//!
//! - tools (`issues_<name>` over MCP): `list`, `get`, `properties`, `create`,
//!   `update`, `close`, `reopen`, also exported to other extensions as
//!   `issues.tartan.rawkode.academy/issues@1`;
//! - typed properties from the repository's configuration
//!   (`settings.properties`, typed with `tartan.rawkode.academy/types` through Issues' CUE
//!   module): stored per issue, checked by kind when written, and never
//!   rewritten when the configuration changes;
//! - pages (`contributes.pages`): `issues`, opened by the `repo.tab`
//!   contribution `issues` (with the open count as its badge), lists issues as
//!   a list `query` over `list` with filters of state (with counts), title or
//!   number and project; `new` holds the form that opens one (action
//!   `create`); `issue` (route `:number`, opened by the `repo.page`
//!   contribution `issue-page`) shows one issue with a `propertyEditor` and a
//!   `markdownEditor` bound to the action `update`, and a close or reopen
//!   button (actions `close`, `reopen`).
//!
//! It needs no permission: everything lives in its own SQLite, one database
//! per repository (`storage.scope: "repo"`), and the author of an issue is
//! the actor the host gives the call.

pub mod issue;
pub mod store;

use serde_json::{json, Value};
use tartan_ext::serde_json;
use tartan_ext::{export, has_right, parse_json, route_param, Actor, Error, Extension, Json, SlotContext};

use issue::{Change, Issue, PropertyDef, State, CREATE_ACTION};

fn not_found(number: u32) -> Error {
	Error::not_found(format!("issue #{number}"))
}

/// The issue called for, unless a `project` was given and it is another's.
fn scoped(args: &Value) -> Result<Issue, Error> {
	let number = issue::number_arg(args)?;
	let project = issue::project_arg(args)?;
	store::get(number)?
		.filter(|found| project.is_none() || found.project == project)
		.ok_or_else(|| not_found(number))
}

fn defs() -> Vec<PropertyDef> {
	issue::property_defs(&tartan_ext::host::config())
}

fn change(args: &Value, change: &Change, defs: &[PropertyDef]) -> Result<Value, Error> {
	let number = scoped(args)?.number;
	let (issue, changed) = store::apply(number, change)?.ok_or_else(|| not_found(number))?;
	Ok(json!({ "issue": issue::issue_json(&issue, false, defs), "changed": changed }))
}

fn state_change(state: State) -> Change {
	Change {
		state: Some(state),
		..Change::default()
	}
}

/// A tool call; `actor` is the caller.
pub fn tool(name: &str, args: &Value, actor: Option<&Actor>) -> Result<Value, Error> {
	let defs = defs();
	match name {
		"list" => {
			let (filter, limit) = issue::list_args(args)?;
			let project = issue::project_arg(args)?;
			let before = issue::before_arg(args)?;
			let search = issue::search_arg(args)?;
			let issues = store::list(filter, project.as_deref(), search.as_deref(), before, limit)?;
			let (open, closed) = store::counts(project.as_deref())?;
			let next_before = (issues.len() == limit as usize)
				.then(|| issues.last().map(|i| i.number))
				.flatten();
			Ok(json!({
				"state": filter.as_str(),
				"project": project,
				"issues": issues.iter().map(|i| issue::issue_json(i, false, &defs)).collect::<Vec<_>>(),
				"open": open,
				"closed": closed,
				"properties": issue::defs_json(&defs),
				"nextBefore": next_before,
			}))
		}
		"get" => Ok(json!({ "issue": issue::issue_json(&scoped(args)?, true, &defs) })),
		"properties" => Ok(json!({ "properties": issue::defs_json(&defs) })),
		"create" => {
			let new = issue::new_issue(args, &defs)?;
			let project = issue::project_arg(args)?;
			let created = store::create(&new, project.as_deref(), &issue::author_of(actor)?)?;
			Ok(json!({ "issue": issue::issue_json(&created, true, &defs) }))
		}
		"update" => change(args, &issue::change_args(args, &defs)?, &defs),
		"close" => change(args, &state_change(State::Closed), &defs),
		"reopen" => change(args, &state_change(State::Open), &defs),
		_ => Err(Error::not_found(format!("tool {name}"))),
	}
}

struct Issues;

impl Extension for Issues {
	fn render(renderer: String, ctx: SlotContext, props: Json) -> Result<Json, Error> {
		let props = parse_json(&props)?;
		let can_write = has_right(&ctx, "write");
		match renderer.as_str() {
			"issues" => {
				let view = issue::ListView::from_props(&props);
				let counts = store::counts(view.project.as_deref())?;
				let projects = store::projects()?;
				Ok(issue::list_doc(counts, &view, &projects, can_write).to_string())
			}
			"new" => Ok(issue::new_doc(&defs()).to_string()),
			"issue" => {
				let number = route_param(&ctx, "number")
					.and_then(|n| n.parse::<u32>().ok())
					.map(Value::from)
					.unwrap_or_else(|| props["number"].clone());
				let found = scoped(&json!({ "number": number }))?;
				Ok(issue::issue_doc(&found, &defs(), can_write).to_string())
			}
			_ => Err(Error::not_found(format!("renderer {renderer}"))),
		}
	}

	fn badges(_ctx: SlotContext) -> Result<Json, Error> {
		let (open, _) = store::counts(None)?;
		Ok(json!({ "open": open }).to_string())
	}

	fn on_action(action: String, payload: Json, ctx: SlotContext) -> Result<Json, Error> {
		let payload = parse_json(&payload)?;
		if action == CREATE_ACTION {
			let defs = defs();
			let parsed = issue::form_args(&payload, &defs).and_then(|args| issue::new_issue(&args, &defs));
			let new = match parsed {
				Ok(new) => new,
				Err(Error::Invalid(message)) => return Ok(issue::refused_result(&message).to_string()),
				Err(e) => return Err(e),
			};
			let created = store::create(&new, None, &issue::author_of(ctx.viewer.as_ref())?)?;
			return Ok(issue::created_result(&created).to_string());
		}
		if !matches!(
			action.as_str(),
			issue::UPDATE_ACTION | issue::CLOSE_ACTION | issue::REOPEN_ACTION
		) {
			return Err(Error::not_found(format!("action {action}")));
		}
		match tool(&action, &payload, ctx.viewer.as_ref()) {
			Ok(result) => {
				let number = result["issue"]["number"].as_u64().unwrap_or_default() as u32;
				Ok(issue::changed_result(number, result["changed"] == true).to_string())
			}
			Err(Error::Invalid(message)) => Ok(issue::refused_result(&message).to_string()),
			Err(e) => Err(e),
		}
	}

	fn call_tool(name: String, args: Json, ctx: SlotContext) -> Result<Json, Error> {
		Ok(tool(&name, &parse_json(&args)?, ctx.viewer.as_ref())?.to_string())
	}
}

export!(Issues);
