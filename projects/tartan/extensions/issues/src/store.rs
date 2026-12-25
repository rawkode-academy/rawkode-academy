//! The `issues` and `comments` tables (`migrations/`). Reads also run in the
//! read-only render; writes only from tools and the tab's action.

use tartan_ext::sql::{self, params, Row, Value};
use tartan_ext::Error;
use tartan_ext::{effects, host};

use tartan_ext::serde_json::{self, Map};

use crate::issue::{Author, Change, Comment, Filter, Issue, NewIssue, State};

const COLUMNS: &str =
	"number, title, body, project, state, author_kind, author_id, on_behalf_of, created_at, updated_at, closed_at, properties, version";

fn time(row: &Row, column: &str) -> Option<u64> {
	row.int(column).and_then(|t| u64::try_from(t).ok())
}

fn issue(row: &Row) -> Option<Issue> {
	Some(Issue {
		number: u32::try_from(row.int("number")?).ok()?,
		title: row.text("title")?.to_string(),
		body: row.text("body").unwrap_or("").to_string(),
		project: row.text("project").map(str::to_string),
		state: State::parse(row.text("state")?)?,
		author: Author {
			kind: row.text("author_kind")?.to_string(),
			id: row.text("author_id")?.to_string(),
			on_behalf_of: row.text("on_behalf_of").map(str::to_string),
		},
		created_at: time(row, "created_at").unwrap_or(0),
		updated_at: time(row, "updated_at").unwrap_or(0),
		closed_at: time(row, "closed_at"),
		properties: row
			.text("properties")
			.and_then(|t| serde_json::from_str(t).ok())
			.unwrap_or_default(),
		version: row
			.int("version")
			.and_then(|v| u32::try_from(v).ok())
			.unwrap_or(1),
	})
}

/// Opens an issue with the repository's next number.
pub fn create(new: &NewIssue, project: Option<&str>, author: &Author) -> Result<Issue, Error> {
	let properties = serde_json::to_string(&new.properties).map_err(|e| Error::internal(e.to_string()))?;
	let at = host::now_ms();
	let next = next_number()?;
	sql::execute(
		"INSERT INTO issues (number, title, body, project, state, author_kind, author_id, on_behalf_of, created_at, updated_at, properties, version) VALUES (?, ?, ?, ?, 'open', ?, ?, ?, ?, ?, ?, 1)",
		&params![
			next,
			new.title.as_str(),
			new.body.as_str(),
			project,
			author.kind.as_str(),
			author.id.as_str(),
			author.on_behalf_of.as_deref(),
			at,
			at,
			properties.as_str()
		],
	)?;
	let created = Issue {
		number: next,
		title: new.title.clone(),
		body: new.body.clone(),
		project: project.map(str::to_string),
		state: State::Open,
		author: author.clone(),
		created_at: at,
		updated_at: at,
		closed_at: None,
		properties: new.properties.clone(),
		version: 1,
	};
	emit_snapshot("issue.created", &created)?;
	Ok(created)
}

/// Emits `x.issues.tartan.rawkode.academy.<kind>` with the issue as it now is. Every write emits one, so a
/// consumer can keep a copy of each issue by keeping the snapshot with the highest `version`;
/// the body is left out.
fn emit_snapshot(kind: &str, issue: &Issue) -> Result<(), Error> {
	let snapshot = serde_json::json!({
		"number": issue.number,
		"title": issue.title,
		"project": issue.project,
		"state": issue.state.as_str(),
		"properties": issue.properties,
		"version": issue.version,
		"updated_at": issue.updated_at,
	});
	effects::emit(kind, None, &snapshot)
}

pub fn get(number: u32) -> Result<Option<Issue>, Error> {
	let row = sql::first(
		&format!("SELECT {COLUMNS} FROM issues WHERE number = ?"),
		&params![number],
	)?;
	Ok(row.as_ref().and_then(issue))
}

/// The newest issues first, of one project when given, and matching `search` when given: a
/// number (`12` or `#12`) matches that issue, and any text the titles containing it, ignoring
/// ASCII case.
pub fn list(
	filter: Filter,
	project: Option<&str>,
	search: Option<&str>,
	keys: &tartan_ext::issues::IssueKeys,
	before: Option<u32>,
	limit: u32,
) -> Result<Vec<Issue>, Error> {
	let mut conditions = Vec::new();
	let mut bound = Vec::new();
	if let Some(search) = search {
		let escaped = search
			.replace('\\', "\\\\")
			.replace('%', "\\%")
			.replace('_', "\\_");
		match search.parse::<u32>().ok().or_else(|| keys.lookup(search).ok()) {
			Some(number) => {
				conditions.push("(number = ? OR title LIKE ? ESCAPE '\\')");
				bound.push(Value::from(number));
			}
			None => conditions.push("title LIKE ? ESCAPE '\\'"),
		}
		bound.push(Value::from(format!("%{escaped}%")));
	}
	if let Filter::Only(state) = filter {
		conditions.push("state = ?");
		bound.push(Value::from(state.as_str()));
	}
	if let Some(root) = project {
		conditions.push("project = ?");
		bound.push(Value::from(root));
	}
	if let Some(number) = before {
		conditions.push("number < ?");
		bound.push(Value::from(number));
	}
	let filtered = if conditions.is_empty() {
		String::new()
	} else {
		format!("WHERE {}", conditions.join(" AND "))
	};
	bound.push(Value::from(limit));
	let rows = sql::query(
		&format!("SELECT {COLUMNS} FROM issues {filtered} ORDER BY number DESC LIMIT ?"),
		&bound,
	)?;
	Ok(rows.iter().filter_map(issue).collect())
}

/// The projects issues are filed against, in order.
pub fn projects() -> Result<Vec<String>, Error> {
	let rows = sql::query(
		"SELECT DISTINCT project FROM issues WHERE project IS NOT NULL ORDER BY project",
		&[],
	)?;
	Ok(rows
		.iter()
		.filter_map(|r| r.text("project").map(str::to_string))
		.collect())
}

/// `(open, closed)`, of one project when given.
pub fn counts(project: Option<&str>) -> Result<(i64, i64), Error> {
	const COUNTS: &str = "SELECT COALESCE(SUM(CASE WHEN state = 'open' THEN 1 ELSE 0 END), 0) AS open, COALESCE(SUM(CASE WHEN state = 'closed' THEN 1 ELSE 0 END), 0) AS closed FROM issues";
	let row = match project {
		None => sql::first(COUNTS, &[])?,
		Some(root) => sql::first(&format!("{COUNTS} WHERE project = ?"), &params![root])?,
	};
	Ok(row.map_or((0, 0), |r| {
		(r.int("open").unwrap_or(0), r.int("closed").unwrap_or(0))
	}))
}

/// Applies one change in a single write: `(issue, changed)`, or None when there is
/// no such issue. A change that alters nothing writes nothing. The caller holds
/// the extension's write lock, so reading the version first is safe.
pub fn apply(number: u32, change: &Change) -> Result<Option<(Issue, bool)>, Error> {
	crate::moves::editable(number)?;
	let Some(current) = get(number)? else {
		return Ok(None);
	};
	if let Some(expected) = change.expected_version {
		if expected != current.version {
			return Err(Error::conflict(format!(
				"issue #{number} changed: it is at version {}",
				current.version
			)));
		}
	}
	let mut properties: Map<String, serde_json::Value> = current.properties.clone();
	for (name, value) in &change.properties {
		if value.is_null() {
			properties.remove(name);
		} else {
			properties.insert(name.clone(), value.clone());
		}
	}
	let next = Issue {
		title: change.title.clone().unwrap_or_else(|| current.title.clone()),
		body: change.body.clone().unwrap_or_else(|| current.body.clone()),
		state: change.state.unwrap_or(current.state),
		properties,
		..current.clone()
	};
	if next == current {
		return Ok(Some((current, false)));
	}
	let at = host::now_ms();
	let closed_at = match (current.state, next.state) {
		(State::Open, State::Closed) => Some(at),
		(State::Closed, State::Open) => None,
		_ => current.closed_at,
	};
	let version = current.version + 1;
	let encoded = serde_json::to_string(&next.properties).map_err(|e| Error::internal(e.to_string()))?;
	sql::execute(
		"UPDATE issues SET title = ?, body = ?, state = ?, properties = ?, version = ?, updated_at = ?, closed_at = ? WHERE number = ?",
		&params![
			next.title.as_str(),
			next.body.as_str(),
			next.state.as_str(),
			encoded.as_str(),
			version,
			at,
			closed_at,
			number
		],
	)?;
	let updated = Issue {
		version,
		updated_at: at,
		closed_at,
		..next
	};
	emit_snapshot("issue.updated", &updated)?;
	Ok(Some((updated, true)))
}

fn comment_row(row: &Row) -> Option<Comment> {
	Some(Comment {
		id: u32::try_from(row.int("id")?).ok()?,
		number: u32::try_from(row.int("number")?).ok()?,
		body: row.text("body")?.to_string(),
		author: Author {
			kind: row.text("author_kind")?.to_string(),
			id: row.text("author_id")?.to_string(),
			on_behalf_of: row.text("on_behalf_of").map(str::to_string),
		},
		created_at: time(row, "created_at")?,
	})
}

/// Adds a comment to issue `number`, which the caller has found, and emits
/// `x.issues.tartan.rawkode.academy.comment.created` without its body.
pub fn comment(number: u32, body: &str, author: &Author) -> Result<Comment, Error> {
	crate::moves::editable(number)?;
	let at = host::now_ms();
	sql::execute(
		"INSERT INTO comments (number, body, author_kind, author_id, on_behalf_of, created_at) VALUES (?, ?, ?, ?, ?, ?)",
		&params![
			number,
			body,
			author.kind.as_str(),
			author.id.as_str(),
			author.on_behalf_of.as_deref(),
			at
		],
	)?;
	let id = sql::first(
		"SELECT MAX(id) AS id FROM comments WHERE number = ?",
		&params![number],
	)?
	.and_then(|r| r.int("id"))
	.and_then(|id| u32::try_from(id).ok())
	.ok_or_else(|| Error::internal("no comment id"))?;
	let created = Comment {
		id,
		number,
		body: body.to_string(),
		author: author.clone(),
		created_at: at,
	};
	effects::emit(
		"comment.created",
		None,
		&serde_json::json!({
			"id": created.id,
			"number": number,
			"author": { "kind": author.kind, "id": author.id },
			"created_at": at,
		}),
	)?;
	Ok(created)
}

/// Issue `number`'s comments, oldest first, at most `limit`.
pub fn comments(number: u32, limit: u32) -> Result<Vec<Comment>, Error> {
	let rows = sql::query(
		"SELECT id, number, body, author_kind, author_id, on_behalf_of, created_at FROM comments WHERE number = ? ORDER BY id LIMIT ?",
		&params![number, limit],
	)?;
	rows.iter()
		.map(|row| comment_row(row).ok_or_else(|| Error::internal("invalid stored comment")))
		.collect()
}

/// What importing one issue did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Imported {
	/// Written with this number.
	Added(u32),
	/// Left alone: the number is taken, or the issue it was moved from is already here as this one.
	Skipped(u32),
}

fn next_number() -> Result<u32, Error> {
	sql::first("SELECT COALESCE(MAX(number), 0) + 1 AS n FROM issues", &[])?
		.and_then(|r| r.int("n"))
		.and_then(|n| u32::try_from(n).ok())
		.filter(|n| (1..=crate::issue::NUMBER_MAX).contains(n))
		.ok_or_else(|| Error::conflict("issue number limit reached"))
}

/// Imports `issue` with its own number (or the next free one), times, state and author, then its
/// comments, and emits the issue's snapshot and each comment as the tools do. Writes nothing
/// when the number is taken or the issue it was moved from is already here.
pub fn import(issue: &crate::import::ImportedIssue) -> Result<Imported, Error> {
	if let Some(from) = &issue.moved_from {
		let here = sql::first(
			"SELECT number FROM issues WHERE moved_from = ?",
			&params![from.as_str()],
		)?
		.and_then(|r| r.int("number"))
		.and_then(|n| u32::try_from(n).ok());
		if let Some(number) = here {
			return Ok(Imported::Skipped(number));
		}
	}
	let number = match issue.number {
		Some(number) if get(number)?.is_some() => return Ok(Imported::Skipped(number)),
		Some(number) => number,
		None => next_number()?,
	};
	let properties = serde_json::to_string(&issue.properties).map_err(|e| Error::internal(e.to_string()))?;
	sql::execute(
		"INSERT INTO issues (number, title, body, project, state, author_kind, author_id, on_behalf_of, created_at, updated_at, closed_at, properties, version, moved_from) VALUES (?, ?, ?, NULL, ?, ?, ?, ?, ?, ?, ?, ?, 1, ?)",
		&params![
			number,
			issue.title.as_str(),
			issue.body.as_str(),
			issue.state.as_str(),
			issue.author.kind.as_str(),
			issue.author.id.as_str(),
			issue.author.on_behalf_of.as_deref(),
			issue.created_at,
			issue.updated_at,
			issue.closed_at,
			properties.as_str(),
			issue.moved_from.as_deref()
		],
	)?;
	let stored = Issue {
		number,
		title: issue.title.clone(),
		body: issue.body.clone(),
		project: None,
		state: issue.state,
		author: issue.author.clone(),
		created_at: issue.created_at,
		updated_at: issue.updated_at,
		closed_at: issue.closed_at,
		properties: issue.properties.clone(),
		version: 1,
	};
	emit_snapshot("issue.created", &stored)?;
	for comment in &issue.comments {
		sql::execute(
			"INSERT INTO comments (number, body, author_kind, author_id, on_behalf_of, created_at) VALUES (?, ?, ?, ?, ?, ?)",
			&params![
				number,
				comment.body.as_str(),
				comment.author.kind.as_str(),
				comment.author.id.as_str(),
				comment.author.on_behalf_of.as_deref(),
				comment.created_at
			],
		)?;
	}
	if !issue.comments.is_empty() {
		let rows = sql::query(
			"SELECT id, created_at, author_kind, author_id FROM comments WHERE number = ? ORDER BY id",
			&params![number],
		)?;
		for row in &rows {
			effects::emit(
				"comment.created",
				None,
				&serde_json::json!({
					"id": row.int("id"),
					"number": number,
					"author": { "kind": row.text("author_kind"), "id": row.text("author_id") },
					"created_at": row.int("created_at"),
				}),
			)?;
		}
	}
	Ok(Imported::Added(number))
}

/// Marks issue `number` moved to `to` (a place such as `project web #12`): comments `note` as
/// `author`, closes it and emits `issue.moved`. An issue already marked moved is left as it is.
/// Returns the issue as it ends up and whether this call changed it; `None` when there is no
/// such issue.
pub fn mark_moved(
	number: u32,
	to: &str,
	note: &str,
	author: &Author,
) -> Result<Option<(Issue, bool)>, Error> {
	let Some(current) = get(number)? else {
		return Ok(None);
	};
	if let Some(row) = sql::first("SELECT moved_to FROM issues WHERE number = ?", &params![number])? {
		if let Some(existing) = row.text("moved_to") {
			if existing != to {
				return Err(Error::conflict("issue was moved to another destination"));
			}
			return Ok(Some((current, false)));
		}
	}
	comment(number, note, author)?;
	sql::execute(
		"UPDATE issues SET moved_to = ? WHERE number = ?",
		&params![to, number],
	)?;
	let closed = apply(
		number,
		&Change {
			state: Some(State::Closed),
			..Change::default()
		},
	)?
	.map(|(issue, _)| issue)
	.unwrap_or(current);
	effects::emit(
		"issue.moved",
		None,
		&serde_json::json!({ "number": number, "to": to, "title": closed.title }),
	)?;
	Ok(Some((closed, true)))
}

/// Fetch one row past the transfer limit so the export can reject incomplete threads.
pub fn move_comments(number: u32) -> Result<Vec<Comment>, Error> {
	comments(number, crate::import::MOVE_COMMENTS_MAX as u32 + 1)
}
