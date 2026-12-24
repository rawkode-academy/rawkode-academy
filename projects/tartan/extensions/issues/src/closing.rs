//! Explicit closing lines in landed commits. Only the repository receives ref.updated.
//! The host consumes commit.targets in that event's transaction, binds the names to
//! installations and delivers private, authorised batches to their on-event handlers.

use tartan_ext::issues::{issue_number, prefixed};
use tartan_ext::serde_json::{json, Value};
use tartan_ext::sql::{self, params};
use tartan_ext::{effects, git, host, parse_json, ui, ActorKind, Error, Event};

use crate::issue::{author_of, state_change, State};
use crate::store;

const MAX_COMMITS: u32 = 500;

fn enabled(settings: &Value) -> bool {
	settings["repository"] == true || settings["projects"].as_array().is_some_and(|p| !p.is_empty())
}

// Return a local project (# for the repository) or a prefix, and the integer issue number.
// Comparing the entire path before considering a prefix prevents partial matches and fallback.
fn target(value: &str, path: &str) -> Option<(String, u32)> {
	let key = match value.split_once('#') {
		Some(("", n)) => return Some(("#".into(), issue_number(n)?)),
		Some((repo, key)) if repo == path && key.contains('-') => key,
		Some((name, n)) if !name.contains('/') => {
			if name.len() > 100
				|| !name.as_bytes().first()?.is_ascii_alphanumeric()
				|| !name
					.bytes()
					.all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
			{
				return None;
			}
			return Some((format!("#{}", name.to_ascii_lowercase()), issue_number(n)?));
		}
		Some(_) => return None,
		None => value,
	};
	let (prefix, n) = prefixed(key)?;
	Some((prefix.to_ascii_uppercase(), n))
}

fn lines<'a>(message: &'a str, path: &'a str) -> impl Iterator<Item = (String, u32)> + 'a {
	// Trim blank lines only. Spaces and indentation in a purported closing line matter.
	message
		.lines()
		.rev()
		.skip_while(|line| line.trim().is_empty())
		.take_while(|line| !line.trim().is_empty())
		.filter_map(move |line| {
			let (keyword, value) = line.split_once(' ')?;
			keyword
				.eq_ignore_ascii_case("Closes:")
				.then(|| target(value, path))?
		})
}

pub(super) fn read(event: &Event) -> Result<(), Error> {
	let settings = host::config();
	let installation = host::installation();
	if !enabled(&settings["closeFromCommits"]) || !installation["project"].is_null() {
		return Ok(());
	}
	// The forge filters untrusted sources, branch creations, imports and non-person pushes
	// before it offers this event to the repository reader.
	let data = parse_json(&event.data)?;
	let (Some(old), Some(new), Some(path)) = (
		data["old"].as_str(),
		data["new"].as_str(),
		installation["repositoryPath"].as_str(),
	) else {
		return Ok(());
	};
	let range = git::commits(&git::CommitQuery {
		since: Some(old.to_owned()),
		until: new.to_owned(),
		path: None,
		limit: MAX_COMMITS,
	})?;
	if range.truncated || range.commits.len() > MAX_COMMITS as usize {
		return record(&data, "Skipped the push. It exceeds the 500-commit read limit.");
	}
	let mut chunk = Vec::new();
	for commit in range.commits {
		for (selector, number) in lines(&commit.message, path) {
			chunk.push(json!([commit.id, selector, number]));
			// Below the per-effect byte bound, even for 100-character project names.
			if chunk.len() == 1000 {
				effects::emit("commit.targets", None, &Value::Array(std::mem::take(&mut chunk)))?;
			}
		}
	}
	if !chunk.is_empty() {
		effects::emit("commit.targets", None, &Value::Array(chunk))?;
	}
	Ok(())
}

pub(super) fn apply(event: &Event) -> Result<(), Error> {
	if event.actor.kind != ActorKind::User || event.source != format!("repo:{}", event.node) {
		return Err(Error::denied(
			"commit closing requires the host's authenticated pusher",
		));
	}
	let author = author_of(Some(&event.actor))?;
	let data = parse_json(&event.data)?;
	let targets = data["targets"]
		.as_array()
		.filter(|v| v.len() <= 50)
		.ok_or_else(|| Error::invalid("invalid issue closure batch"))?;
	for row in targets {
		let sha = row[0].as_str().ok_or_else(|| Error::invalid("missing commit"))?;
		let number = row[1]
			.as_u64()
			.and_then(|n| u32::try_from(n).ok())
			.ok_or_else(|| Error::invalid("missing issue number"))?;
		// A commit is spent even if the issue was already closed. A retry after a
		// reopen must not close it again. All writes and emitted snapshots commit together.
		if sql::execute(
			"INSERT OR IGNORE INTO commit_closures (sha, number, landed_by) VALUES (?, ?, ?)",
			&params![sha, number, author.id.as_str()],
		)? == 0
		{
			continue;
		}
		if let Some((_, true)) = store::apply(number, &state_change(State::Closed))? {
			let body = format!("Closed by landed commit `{sha}`.");
			store::comment(number, &body, &author)?;
		}
	}
	Ok(())
}

fn record(data: &Value, detail: &str) -> Result<(), Error> {
	let push = data["host_seq"]
		.as_u64()
		.ok_or_else(|| Error::invalid("missing push sequence"))?;
	sql::execute(
		"INSERT OR IGNORE INTO closing_failures (push, detail) VALUES (?, ?)",
		&params![push, detail],
	)?;
	Ok(())
}

pub(super) fn failed(event: &Event) -> Result<(), Error> {
	let data = parse_json(&event.data)?;
	record(
		&data,
		data["detail"].as_str().unwrap_or("Could not close issues."),
	)
}

pub(super) fn notices(doc: &mut Value) -> Result<(), Error> {
	let failures = sql::query(
		"SELECT push, detail FROM closing_failures ORDER BY push DESC LIMIT 5",
		&[],
	)?;
	if !failures.is_empty() {
		let mut notices = Vec::new();
		for row in failures {
			let push = row.int("push").unwrap_or_default();
			notices.push(ui::alert(
				ui::Tone::Warning,
				&format!("Push {push}"),
				row.text("detail").map(ui::text),
			));
		}
		notices.push(doc["root"].take());
		doc["root"] = ui::stack(notices);
	}
	Ok(())
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn only_complete_lines_in_the_final_paragraph() {
		let path = "acme/team/store";
		assert_eq!(target("store#WEB-1", "store"), Some(("WEB".into(), 1)));
		assert_eq!(target("store#1", "store"), Some(("#store".into(), 1)));
		assert_eq!(target("other#WEB-1", "store"), None);
		let example = "Fixes #1\nCloses: #2\n\nCloses: #3\r\nclOses: SiTe#4\r\nCloses: web-5\nCloses: acme/team/store#WEB-6\n \n";
		assert_eq!(
			lines(example, path).collect::<Vec<_>>(),
			[
				("WEB".into(), 6),
				("WEB".into(), 5),
				("#site".into(), 4),
				("#".into(), 3)
			]
		);
		for line in [
			"Fixes WEB-1",
			"> Closes: WEB-1",
			" Closes: WEB-1",
			"- Closes: #1",
			"Closes:  WEB-1",
			"Closes: WEB-1 ",
			"Closes: #1, #2",
			"Closes: [WEB-1](url)",
			"Closes: WEB-1\n\nLater",
			"Closes: other/wiki#WEB-1",
			"Closes: acme/team/store#1",
			"Closes: Acme/team/store#WEB-1",
			"Closes: acme//team/store#WEB-1",
			"Closes: WEB-01",
			"Closes: WEB-0",
			"Closes: WEB-2147483648",
			"Closes: #WEB-1",
		] {
			assert_eq!(lines(line, path).count(), 0, "{line}");
		}
		assert_eq!(lines("Closes: acme/team/store#WEB-1", "other/wiki").count(), 0);
		assert!(!enabled(&json!({})));
		assert!(enabled(&json!({"projects":["site"]})));
	}

	#[test]
	fn large_push_and_many_lines() {
		let long = "x".repeat(16_384) + "\n\nCloses: WEB-1";
		assert_eq!((0..500).flat_map(|_| lines(&long, "acme/site")).count(), 500);
		let many = (1..=257).map(|n| format!("Closes: #{n}\n")).collect::<String>();
		assert_eq!(lines(&many, "acme/site").count(), 257);
	}
}
