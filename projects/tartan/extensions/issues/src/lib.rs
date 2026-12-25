//! `issues.tartan.rawkode.academy`: per-repository issues for Tartan, written in Rust and
//! run as a WebAssembly component. An issue may belong to a project: every
//! tool takes an optional `project`, the project's root path. The extension
//! cannot see the project graph; the kernel's JSON route resolves a project's
//! name to that path and refuses a project with the extension switched off.
//!
//! - tools (`issues_<name>` over MCP): `list`, `get`, `properties`, `create`,
//!   `update`, `close`, `reopen`, `comment`, `import` (issues from another forge, with
//!   their own numbers and authors, or moved from another Issues installation), `export`, `reserve-move` and
//!   `moved` (the kernel coordinates moves between a repository and its projects), also
//!   exported to other extensions as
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
//!   button (actions `close`, `reopen`), then its comments and a form to add one
//!   (action `comment`);
//! - rights: `list`, `get` and `properties` read; `create` and `comment` (tools
//!   and actions) need `participate`, so a forge's participants open issues
//!   and comment, though `create` refuses their property values; the rest need
//!   `write`;
//! - failing schedules: Cuenv Build beside it, when set to, reports scheduled runs that fail, and
//!   Issues keeps one issue per pipeline (`schedules`).
//!
//! The repository installation reads Git for opt-in closing lines. Each installation
//! keeps its own SQLite database. The author of an issue is
//! the actor the host gives the call, or Cuenv Build for a failing schedule.

mod closing;
pub mod import;
pub mod issue;
mod moves;
pub mod schedules;
pub mod store;

use serde_json::{json, Value};
use tartan_ext::issues::IssueKeys;
use tartan_ext::serde_json;
use tartan_ext::{export, parse_json, route_param, Actor, Error, Event, Extension, Json, SlotContext};

use issue::{state_change, Access, Change, Issue, PropertyDef, State, COMMENTS_SHOWN, CREATE_ACTION};

fn not_found(number: u32) -> Error {
	Error::not_found(format!("issue #{number}"))
}

/// The issue called for, unless a `project` was given and it is another's.
fn scoped(args: &Value) -> Result<Issue, Error> {
	let number = issue::number_arg(args)?;
	scoped_number(args, number)
}

fn scoped_number(args: &Value, number: u32) -> Result<Issue, Error> {
	let project = issue::project_arg(args)?;
	store::get(number)?
		.filter(|found| project.is_none() || found.project == project)
		.ok_or_else(|| not_found(number))
}

fn defs() -> Vec<PropertyDef> {
	issue::property_defs(&tartan_ext::host::config())
}

fn change(args: &Value, change: &Change, defs: &[PropertyDef], keys: &IssueKeys) -> Result<Value, Error> {
	let number = scoped(args)?.number;
	let (issue, changed) = store::apply(number, change)?.ok_or_else(|| not_found(number))?;
	Ok(json!({ "issue": issue::issue_json(&issue, false, defs, keys), "changed": changed }))
}

/// A tool call; `actor` is the caller and `access` what it may do. The host has already
/// checked each tool's declared `access`; `create` also refuses property values from those
/// who may only participate.
pub fn tool(name: &str, args: &Value, actor: Option<&Actor>, access: Access) -> Result<Value, Error> {
	let defs = defs();
	let keys = IssueKeys::from_project(&tartan_ext::host::installation()["project"]);
	if name != "get" && args.get("key").is_some() {
		return Err(Error::invalid("key is only accepted by get"));
	}
	match name {
		"list" => {
			let (filter, limit) = issue::list_args(args)?;
			let project = issue::project_arg(args)?;
			let before = issue::before_arg(args)?;
			let search = issue::search_arg(args)?;
			let issues = store::list(
				filter,
				project.as_deref(),
				search.as_deref(),
				&keys,
				before,
				limit,
			)?;
			let (open, closed) = store::counts(project.as_deref())?;
			let next_before = (issues.len() == limit as usize)
				.then(|| issues.last().map(|i| i.number))
				.flatten();
			Ok(json!({
				"state": filter.as_str(),
				"project": project,
				"issues": issues.iter().map(|i| issue::issue_json(i, false, &defs, &keys)).collect::<Vec<_>>(),
				"open": open,
				"closed": closed,
				"properties": issue::defs_json(&defs),
				"nextBefore": next_before,
			}))
		}
		"get" => {
			let found = scoped_number(args, issue::get_number(args, &keys)?)?;
			let comments = store::comments(found.number, COMMENTS_SHOWN)?;
			Ok(json!({
				"issue": issue::issue_json(&found, true, &defs, &keys),
				"comments": comments.iter().map(issue::comment_json).collect::<Vec<_>>(),
			}))
		}
		"properties" => Ok(json!({ "properties": issue::defs_json(&defs) })),
		"create" => {
			let new = issue::new_issue(args, &defs)?;
			issue::properties_allowed(&new, access)?;
			let project = issue::project_arg(args)?;
			let created = store::create(&new, project.as_deref(), &issue::author_of(actor)?)?;
			Ok(json!({ "issue": issue::issue_json(&created, true, &defs, &keys) }))
		}
		"update" => change(args, &issue::change_args(args, &defs)?, &defs, &keys),
		"close" => change(args, &state_change(State::Closed), &defs, &keys),
		"reopen" => change(args, &state_change(State::Open), &defs, &keys),
		"comment" => {
			let body = issue::comment_body(args)?;
			let found = scoped(args)?;
			let comment = store::comment(found.number, &body, &issue::author_of(actor)?)?;
			Ok(json!({ "comment": issue::comment_json(&comment) }))
		}
		"reserve-move" => moves::reserve(&scoped(args)?, args),
		"import" if args.get("transferId").is_some() => moves::accept(args, &defs, &keys),
		"import" => {
			let mut imported = Vec::new();
			let mut skipped = Vec::new();
			let mut dropped = serde_json::Map::new();
			for issue in import::import_args(args, &defs)? {
				match store::import(&issue)? {
					store::Imported::Added(number) => {
						imported.push(number);
						if !issue.dropped.is_empty() {
							dropped.insert(number.to_string(), json!(issue.dropped));
						}
					}
					store::Imported::Skipped(number) => skipped.push(number),
				}
			}
			let mut result = json!({ "imported": imported, "skipped": skipped, "dropped": dropped });
			if args["source"] == "tartan" && imported.len() + skipped.len() == 1 {
				if let Some(number) = imported.first().or_else(|| skipped.first()) {
					result["key"] = json!(keys.key(number));
				}
			}
			Ok(result)
		}
		"export" => {
			let found = scoped(args)?;
			let comments = store::move_comments(found.number)?;
			let item = issue::export_json(&found, &comments);
			import::check_move(&item)?;
			Ok(json!({ "issue": item }))
		}
		"moved" => {
			let number = issue::number_arg(args)?;
			let to = issue::text_arg(args, "to", 300)?;
			let note = issue::comment_body(&json!({ "body": args["note"] }))?;
			if let Some(receipt) = args.get("receipt") {
				moves::complete(number, &to, receipt)?;
			}
			let (moved, changed) = store::mark_moved(number, &to, &note, &issue::author_of(actor)?)?
				.ok_or_else(|| not_found(number))?;
			Ok(json!({ "issue": issue::issue_json(&moved, false, &defs, &keys), "changed": changed }))
		}
		_ => Err(Error::not_found(format!("tool {name}"))),
	}
}

struct Issues;

impl Extension for Issues {
	fn on_event(event: Event) -> Result<(), Error> {
		match event.kind.as_str() {
			"ref.updated" => closing::read(&event),
			"issues.close" => closing::apply(&event),
			"issues.closing-failed" => closing::failed(&event),
			_ => schedules::on_event(&event),
		}
	}

	fn render(renderer: String, ctx: SlotContext, props: Json) -> Result<Json, Error> {
		let props = parse_json(&props)?;
		let access = Access::of(&ctx.rights);
		match renderer.as_str() {
			"issues" => {
				let view = issue::ListView::from_props(&props);
				let counts = store::counts(view.project.as_deref())?;
				let projects = store::projects()?;
				let mut doc = issue::list_doc(counts, &view, &projects, access.participate);
				closing::notices(&mut doc)?;
				Ok(doc.to_string())
			}
			"new" => Ok(issue::new_doc(&defs(), access, props["dialog"] == true).to_string()),
			"issue" => {
				let number = route_param(&ctx, "number")
					.and_then(|n| n.parse::<u32>().ok())
					.map(Value::from)
					.unwrap_or_else(|| props["number"].clone());
				let found = scoped(&json!({ "number": number }))?;
				let comments = store::comments(found.number, COMMENTS_SHOWN)?;
				Ok(issue::issue_doc(
					&found,
					&comments,
					&defs(),
					access,
					&IssueKeys::from_context(&ctx).key(found.number),
				)
				.to_string())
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
		let keys = IssueKeys::from_context(&ctx);
		let access = Access::of(&ctx.rights);
		if action == CREATE_ACTION {
			let all = defs();
			// The form shows properties only to those who may write; others' fields are ignored.
			let defs = if access.write { all.as_slice() } else { &[] };
			let parsed = issue::form_args(&payload, defs).and_then(|args| issue::new_issue(&args, defs));
			let new = match parsed {
				Ok(new) => new,
				Err(Error::Invalid(message)) => return Ok(issue::refused_result(&message).to_string()),
				Err(e) => return Err(e),
			};
			let created = store::create(&new, None, &issue::author_of(ctx.viewer.as_ref())?)?;
			return Ok(issue::created_result(&created, &keys.key(created.number)).to_string());
		}
		if action == issue::COMMENT_ACTION {
			return match tool(&action, &payload, ctx.viewer.as_ref(), access) {
				Ok(result) => {
					let number = result["comment"]["number"].as_u64().unwrap_or_default() as u32;
					Ok(issue::commented_result(&keys.key(number)).to_string())
				}
				Err(Error::Invalid(message)) => Ok(issue::refused_result(&message).to_string()),
				Err(e) => Err(e),
			};
		}
		if !matches!(
			action.as_str(),
			issue::UPDATE_ACTION | issue::CLOSE_ACTION | issue::REOPEN_ACTION
		) {
			return Err(Error::not_found(format!("action {action}")));
		}
		match tool(&action, &payload, ctx.viewer.as_ref(), access) {
			Ok(result) => {
				let number = result["issue"]["number"].as_u64().unwrap_or_default() as u32;
				Ok(issue::changed_result(&keys.key(number), result["changed"] == true).to_string())
			}
			Err(Error::Invalid(message)) => Ok(issue::refused_result(&message).to_string()),
			Err(e) => Err(e),
		}
	}

	fn call_tool(name: String, args: Json, ctx: SlotContext) -> Result<Json, Error> {
		let access = Access::of(&ctx.rights);
		Ok(tool(&name, &parse_json(&args)?, ctx.viewer.as_ref(), access)?.to_string())
	}
}

export!(Issues);
