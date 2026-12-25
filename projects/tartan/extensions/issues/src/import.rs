//! The `import` tool: issues and their comments from another forge, such as GitHub, kept with
//! their own numbers, states, times and authors. Parsing is here and pure; `store::import`
//! writes.
//!
//! An imported author is not a person of this forge: it is stored as the kind `imported` and the
//! id `<source>:<login>` (`github:octocat`), and shown as `@octocat (GitHub)`. An issue whose
//! number is already taken is skipped, so running the same import again adds only what is new.
//!
//! The source `tartan` is another Issues installation of the same forge, as the kernel moves an
//! issue between a repository and its projects: authors are the forge's own (`{kind, id}`), an
//! issue without a number takes the next free one, and `movedFrom` names where it came from, so
//! moving the same issue again finds the one moved before instead of adding another.

use serde_json::{Map, Value};
use tartan_ext::serde_json;
use tartan_ext::Error;

use crate::issue::{
	checked_properties, Author, PropertyDef, State, BODY_MAX_CHARS, COMMENT_MAX_CHARS, NUMBER_MAX,
	TITLE_MAX_CHARS,
};

/// The author kind of imported issues and comments.
pub const IMPORTED_KIND: &str = "imported";
/// The most issues one call imports.
pub const IMPORT_BATCH_MAX: usize = 50;
/// External import policy. Moves must preserve every comment or fail.
pub const IMPORT_COMMENTS_MAX: usize = 500;
/// One issue.created plus one comment.created per row, within the host's
/// 256-effect transaction. The host rejects the entire call on overflow.
pub const MOVE_COMMENTS_MAX: usize = 255;
/// Leave room in the 1 MiB actor request and reply for JSON escaping,
/// the tool envelope, provenance and the caller's identity.
const MOVE_BYTES_MAX: usize = 384 * 1024;

pub fn check_move(item: &Value) -> Result<(), Error> {
	if item["comments"]
		.as_array()
		.is_some_and(|items| items.len() > MOVE_COMMENTS_MAX)
	{
		return Err(Error::invalid(format!(
			"cannot move an issue with more than {MOVE_COMMENTS_MAX} comments in one transaction"
		)));
	}
	if item.to_string().len() > MOVE_BYTES_MAX {
		return Err(Error::invalid(
			"cannot move an issue larger than 384 KiB including its comments",
		));
	}
	Ok(())
}

/// The longest source name, such as `github`.
const SOURCE_MAX: usize = 40;
/// The longest login.
const LOGIN_MAX: usize = 100;
/// The source of issues moved from another Issues installation of this forge.
pub const TARTAN_SOURCE: &str = "tartan";
/// The longest author kind or id of the forge, and `movedFrom`.
const ID_MAX: usize = 300;

/// One comment to import.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportedComment {
	pub author: Author,
	pub body: String,
	pub created_at: u64,
}

/// One issue to import.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportedIssue {
	/// Its number, or `None` for the next free one (source `tartan` only).
	pub number: Option<u32>,
	/// Where a moved issue came from (source `tartan` only).
	pub moved_from: Option<String>,
	/// The properties given that the repository does not have, or whose values do not fit.
	pub dropped: Vec<String>,
	pub title: String,
	pub body: String,
	pub state: State,
	pub author: Author,
	pub created_at: u64,
	pub updated_at: u64,
	pub closed_at: Option<u64>,
	pub properties: Map<String, Value>,
	pub comments: Vec<ImportedComment>,
}

/// Cuts `text` to `max` characters, saying so at the end when it had to.
fn clip(text: &str, max: usize) -> String {
	if text.chars().count() <= max {
		return text.to_string();
	}
	const NOTE: &str = "\n\n_(cut short on import)_";
	let keep = max - NOTE.chars().count();
	let mut clipped: String = text.chars().take(keep).collect();
	clipped.push_str(NOTE);
	clipped
}

/// A title as `create` takes one: one line, trimmed, at most [`TITLE_MAX_CHARS`], never empty.
fn title(value: &Value) -> String {
	let line = value
		.as_str()
		.unwrap_or_default()
		.split(['\n', '\r'])
		.map(str::trim)
		.filter(|part| !part.is_empty())
		.collect::<Vec<_>>()
		.join(" ");
	if line.is_empty() {
		return "(untitled)".to_string();
	}
	if line.chars().count() > TITLE_MAX_CHARS {
		let mut cut: String = line.chars().take(TITLE_MAX_CHARS - 1).collect();
		cut.push('…');
		return cut;
	}
	line
}

fn source(args: &Value) -> Result<String, Error> {
	let source = args["source"].as_str().unwrap_or_default();
	let valid = !source.is_empty()
		&& source.len() <= SOURCE_MAX
		&& source
			.bytes()
			.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
	if !valid {
		return Err(Error::invalid("source is a lowercase name, such as github"));
	}
	Ok(source.to_string())
}

fn author(source: &str, value: &Value) -> Result<Author, Error> {
	if source == TARTAN_SOURCE {
		return forge_author(value);
	}
	let login = value.as_str().unwrap_or_default().trim();
	let valid = !login.is_empty()
		&& login.chars().count() <= LOGIN_MAX
		&& !login.chars().any(|c| c.is_whitespace() || c.is_control());
	if !valid {
		return Err(Error::invalid("author is the login it had at the source"));
	}
	Ok(Author {
		kind: IMPORTED_KIND.to_string(),
		id: format!("{source}:{login}"),
		on_behalf_of: None,
	})
}

/// An author of this forge, as a tool returns one: `{kind, id, onBehalfOf?}`.
fn forge_author(value: &Value) -> Result<Author, Error> {
	let part = |name: &str| {
		value[name]
			.as_str()
			.filter(|text| {
				!text.is_empty() && text.chars().count() <= ID_MAX && !text.chars().any(char::is_control)
			})
			.map(str::to_string)
	};
	let (Some(kind), Some(id)) = (part("kind"), part("id")) else {
		return Err(Error::invalid("author is the forge's {kind, id}"));
	};
	Ok(Author {
		kind,
		id,
		on_behalf_of: part("onBehalfOf"),
	})
}

fn time(value: &Value, name: &str) -> Result<u64, Error> {
	value
		.as_u64()
		.ok_or_else(|| Error::invalid(format!("{name} is a Unix time in milliseconds")))
}

/// The values among `given` that fit the repository's properties, and the names of those left
/// out. A value that does not fit, or names a property the repository does not have, is left
/// out rather than failing the issue.
fn fitting_properties(given: &Value, defs: &[PropertyDef]) -> (Map<String, Value>, Vec<String>) {
	let mut kept = Map::new();
	let mut dropped = Vec::new();
	if let Some(given) = given.as_object() {
		for (name, value) in given {
			if value.is_null() {
				continue;
			}
			let one = Value::Object(Map::from_iter([(name.clone(), value.clone())]));
			match checked_properties(&one, defs) {
				Ok(checked) => kept.extend(checked.into_iter().filter(|(_, v)| !v.is_null())),
				Err(_) => dropped.push(name.clone()),
			}
		}
	}
	(kept, dropped)
}

fn comment(source: &str, value: &Value) -> Result<Option<ImportedComment>, Error> {
	if source == TARTAN_SOURCE {
		return Ok(Some(ImportedComment {
			author: author(source, &value["author"])?,
			body: crate::issue::comment_body(value)?,
			created_at: time(&value["createdAt"], "a comment's createdAt")?,
		}));
	}
	let body = value["body"].as_str().unwrap_or_default().trim_end();
	if body.trim().is_empty() {
		return Ok(None);
	}
	Ok(Some(ImportedComment {
		author: author(source, &value["author"])?,
		body: clip(body, COMMENT_MAX_CHARS),
		created_at: time(&value["createdAt"], "a comment's createdAt")?,
	}))
}

fn issue(source: &str, value: &Value, defs: &[PropertyDef]) -> Result<ImportedIssue, Error> {
	let tartan = source == TARTAN_SOURCE;
	if tartan {
		check_move(value)?;
	}
	let number = match &value["number"] {
		Value::Null if tartan => None,
		given => Some(
			given
				.as_u64()
				.and_then(|n| u32::try_from(n).ok())
				.filter(|n| (1..=NUMBER_MAX).contains(n))
				.ok_or_else(|| Error::invalid("number is a positive integer"))?,
		),
	};
	let moved_from = match &value["movedFrom"] {
		Value::Null => None,
		Value::String(text) if tartan && !text.is_empty() && text.chars().count() <= ID_MAX => {
			Some(text.clone())
		}
		_ => {
			return Err(Error::invalid(
				"movedFrom names the issue's place in this forge, for the source tartan",
			))
		}
	};
	let state = match &value["state"] {
		Value::Null => State::Open,
		Value::String(s) => State::parse(s).ok_or_else(|| Error::invalid("state is open or closed"))?,
		_ => return Err(Error::invalid("state is open or closed")),
	};
	let created_at = time(&value["createdAt"], "createdAt")?;
	let updated_at = match &value["updatedAt"] {
		Value::Null => created_at,
		v => time(v, "updatedAt")?.max(created_at),
	};
	let closed_at = match (state, &value["closedAt"]) {
		(State::Open, _) => None,
		(State::Closed, Value::Null) => Some(updated_at),
		(State::Closed, v) => Some(time(v, "closedAt")?),
	};
	let comments = match &value["comments"] {
		Value::Null => Vec::new(),
		Value::Array(items) => {
			let items = if tartan {
				&items[..]
			} else {
				&items[..items.len().min(IMPORT_COMMENTS_MAX)]
			};
			items
				.iter()
				.map(|c| comment(source, c))
				.filter_map(Result::transpose)
				.collect::<Result<_, _>>()?
		}
		_ => return Err(Error::invalid("comments is a list")),
	};
	let (properties, dropped) = fitting_properties(&value["properties"], defs);
	Ok(ImportedIssue {
		number,
		moved_from,
		dropped,
		title: title(&value["title"]),
		body: clip(
			value["body"].as_str().unwrap_or_default().trim_end(),
			BODY_MAX_CHARS,
		),
		state,
		author: author(source, &value["author"])?,
		created_at,
		updated_at,
		closed_at,
		properties,
		comments,
	})
}

/// The `import` tool's arguments: `source` and at most [`IMPORT_BATCH_MAX`] `issues`.
pub fn import_args(args: &Value, defs: &[PropertyDef]) -> Result<Vec<ImportedIssue>, Error> {
	let source = source(args)?;
	let issues = args["issues"]
		.as_array()
		.ok_or_else(|| Error::invalid("issues is a list"))?;
	if issues.len() > IMPORT_BATCH_MAX {
		return Err(Error::invalid(format!(
			"at most {IMPORT_BATCH_MAX} issues are imported at once"
		)));
	}
	issues
		.iter()
		.enumerate()
		.map(|(at, value)| issue(&source, value, defs).map_err(|e| prefixed(at, e)))
		.collect()
}

fn prefixed(at: usize, error: Error) -> Error {
	match error {
		Error::Invalid(message) => Error::invalid(format!("issues[{at}]: {message}")),
		other => other,
	}
}

/// How an imported author is shown: `@octocat (GitHub)`; `None` for any other author.
pub fn imported_name(author: &Author) -> Option<String> {
	if author.kind != IMPORTED_KIND {
		return None;
	}
	let (source, login) = author.id.split_once(':')?;
	let source = match source {
		"github" => "GitHub".to_string(),
		"gitlab" => "GitLab".to_string(),
		other => other.to_string(),
	};
	Some(format!("@{login} ({source})"))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
	use super::*;
	use serde_json::json;

	fn defs() -> Vec<PropertyDef> {
		crate::issue::property_defs(&json!({
			"properties": {
				"labels": {"name": "labels", "kind": "multiselect", "options": ["bug", "docs"]},
			}
		}))
	}

	#[test]
	fn a_moved_issue_keeps_its_forge_authors_and_takes_the_next_number() {
		let args = json!({
			"source": "tartan",
			"issues": [{
				"title": "Wrongly filed",
				"author": {"kind": "user", "id": "acct_1"},
				"createdAt": 1000,
				"movedFrom": "#1544",
				"properties": {"labels": ["bug"], "priority": "high"},
				"comments": [{"author": {"kind": "agent", "id": "bot", "onBehalfOf": "acct_1"}, "body": "seen", "createdAt": 2000}],
			}]
		});
		let issue = &import_args(&args, &defs()).unwrap()[0];
		assert_eq!(issue.number, None);
		assert_eq!(issue.moved_from.as_deref(), Some("#1544"));
		assert_eq!(issue.author.kind, "user");
		assert_eq!(issue.author.id, "acct_1");
		assert_eq!(issue.comments[0].author.on_behalf_of.as_deref(), Some("acct_1"));
		assert_eq!(issue.properties["labels"], json!(["bug"]));
		assert_eq!(issue.dropped, vec!["priority".to_string()]);
	}

	#[test]
	fn only_a_move_may_leave_out_the_number_or_say_where_it_came_from() {
		let base = json!({"title": "t", "author": "octocat", "createdAt": 1});
		let mut without_number = base.clone();
		without_number["number"] = Value::Null;
		assert!(import_args(&json!({"source": "github", "issues": [without_number]}), &defs()).is_err());
		let mut moved = base.clone();
		moved["number"] = json!(3);
		moved["movedFrom"] = json!("#1");
		assert!(import_args(&json!({"source": "github", "issues": [moved]}), &defs()).is_err());
		let login_author = json!({"title": "t", "author": "octocat", "createdAt": 1});
		assert!(
			import_args(&json!({"source": "tartan", "issues": [login_author]}), &defs()).is_err(),
			"a move's authors are the forge's"
		);
	}

	#[test]
	fn an_issue_keeps_its_number_state_times_and_author() {
		let args = json!({
			"source": "github",
			"issues": [{
				"number": 42,
				"title": "  Crash on start\nwith details ",
				"body": "It crashes.",
				"state": "closed",
				"author": "octocat",
				"createdAt": 1000,
				"updatedAt": 3000,
				"closedAt": 2000,
				"properties": {"labels": ["bug", "unknown"], "missing": "x"},
				"comments": [
					{"author": "hubot", "body": "Same here", "createdAt": 1500},
					{"author": "hubot", "body": "   ", "createdAt": 1600},
				],
			}],
		});
		let issues = import_args(&args, &defs()).unwrap();
		let issue = &issues[0];
		assert_eq!(issue.number, Some(42));
		assert_eq!(issue.title, "Crash on start with details");
		assert_eq!(issue.state, State::Closed);
		assert_eq!(issue.closed_at, Some(2000));
		assert_eq!(issue.author.kind, "imported");
		assert_eq!(issue.author.id, "github:octocat");
		assert!(
			issue.properties.is_empty(),
			"an option the repository lacks is dropped with its list"
		);
		assert_eq!(issue.comments.len(), 1, "an empty comment is skipped");
		assert_eq!(issue.comments[0].author.id, "github:hubot");
	}

	#[test]
	fn fitting_values_are_kept() {
		let args = json!({"source": "github", "issues": [{
			"number": 1, "title": "t", "author": "a", "createdAt": 1, "properties": {"labels": ["bug"]},
		}]});
		let issue = &import_args(&args, &defs()).unwrap()[0];
		assert_eq!(issue.properties["labels"], json!(["bug"]));
		assert_eq!(issue.state, State::Open);
		assert_eq!(issue.closed_at, None);
	}

	#[test]
	fn long_text_is_cut_and_said_so() {
		let long = "x".repeat(BODY_MAX_CHARS + 10);
		let args = json!({"source": "github", "issues": [{
			"number": 1, "title": "y".repeat(300), "body": long, "author": "a", "createdAt": 1,
		}]});
		let issue = &import_args(&args, &defs()).unwrap()[0];
		assert_eq!(issue.title.chars().count(), TITLE_MAX_CHARS);
		assert_eq!(issue.body.chars().count(), BODY_MAX_CHARS);
		assert!(issue.body.ends_with("_(cut short on import)_"));
	}

	#[test]
	fn bad_input_is_refused() {
		let one = |issue: Value| json!({"source": "github", "issues": [issue]});
		assert!(import_args(&json!({"source": "GitHub", "issues": []}), &[]).is_err());
		assert!(import_args(
			&one(json!({"number": 0, "title": "t", "author": "a", "createdAt": 1})),
			&[]
		)
		.is_err());
		assert!(import_args(
			&one(json!({"number": 1, "title": "t", "author": "", "createdAt": 1})),
			&[]
		)
		.is_err());
		assert!(import_args(&one(json!({"number": 1, "title": "t", "author": "a"})), &[]).is_err());
		let many: Vec<Value> = (1..=51)
			.map(|n| json!({"number": n, "title": "t", "author": "a", "createdAt": 1}))
			.collect();
		assert!(import_args(&json!({"source": "github", "issues": many}), &[]).is_err());
	}

	#[test]
	fn imported_authors_are_named_with_their_source() {
		let author = Author {
			kind: IMPORTED_KIND.into(),
			id: "github:octocat".into(),
			on_behalf_of: None,
		};
		assert_eq!(imported_name(&author).as_deref(), Some("@octocat (GitHub)"));
		let person = Author {
			kind: "user".into(),
			id: "acct_x".into(),
			on_behalf_of: None,
		};
		assert_eq!(imported_name(&person), None);
	}

	#[test]
	fn moves_are_lossless_or_refused_before_writing() {
		let author = json!({"kind": "agent", "id": "bot", "onBehalfOf": "user"});
		let args = |count: usize, body: &str| {
			let comments: Vec<_> = (1..=count)
				.map(|n| {
					json!({
						"author": author, "createdAt": n, "body": format!("{n}{body}")
					})
				})
				.collect();
			json!({"source": "tartan", "issues": [{
				"title": "Long thread", "author": author, "createdAt": 0,
				"movedFrom": "#7", "comments": comments
			}]})
		};
		let accepted = import_args(&args(255, "!"), &[]).unwrap();
		assert_eq!(accepted[0].comments.len(), 255);
		for (i, comment) in accepted[0].comments.iter().enumerate() {
			assert_eq!(comment.created_at, (i + 1) as u64);
			assert_eq!(comment.author.on_behalf_of.as_deref(), Some("user"));
			assert_eq!(comment.body, format!("{}!", i + 1));
		}
		for count in [256, 500, 501] {
			let payload = args(count, "");
			assert!(check_move(&payload["issues"][0]).is_err());
			assert!(import_args(&payload, &[]).is_err());
		}
		// Each row fits on its own. The complete transfer exceeds an actor message.
		let huge = args(100, &"x".repeat(12_000));
		assert!(check_move(&huge["issues"][0]).is_err());
		assert!(import_args(&huge, &[]).is_err());
		let mut malformed = args(1, "");
		malformed["issues"][0]["comments"][0]["body"] = json!(" ");
		assert!(import_args(&malformed, &[]).is_err());
	}
}
