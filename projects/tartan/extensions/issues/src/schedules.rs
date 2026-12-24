//! One issue per scheduled pipeline that fails, from the events of Cuenv Build beside it
//! (`x.cuenv-build.tartan.rawkode.academy.schedule.failed` and `.passed`, which its setting
//! `scheduleIssues` turns on). A failure opens the issue, or comments on the open one at most
//! once a day; the run that passes comments on it and closes it. An issue that a person closed
//! stays closed: the next failure opens a new one.

use tartan_ext::serde_json::Value;
use tartan_ext::sql::{self, params};
use tartan_ext::{host, parse_json, Error, Event};

use crate::issue::{date, state_change, Author, Issue, NewIssue, State, TITLE_MAX_CHARS};
use crate::store;

/// Cuenv Build's id: the author of what is written here, and where its runs are shown.
pub const CUENV_BUILD: &str = "cuenv-build.tartan.rawkode.academy";
const FAILED: &str = "x.cuenv-build.tartan.rawkode.academy.schedule.failed";
const PASSED: &str = "x.cuenv-build.tartan.rawkode.academy.schedule.passed";

/// The time between two comments about failures.
const COMMENT_EVERY_MS: u64 = 24 * 60 * 60 * 1000;

fn author() -> Author {
	Author {
		kind: "ext".to_string(),
		id: CUENV_BUILD.to_string(),
		on_behalf_of: None,
	}
}

/// How the author of what is written here is shown; `None` for any other author.
pub fn reporter_name(author: &Author) -> Option<String> {
	(*author == self::author()).then(|| "Cuenv Build".to_string())
}

/// What Cuenv Build says about a pipeline.
#[derive(Debug, PartialEq, Eq)]
struct Report {
	project: String,
	pipeline: String,
	outcome: String,
	at_ms: u64,
	run_id: Option<String>,
}

/// `text` as it may stand inside a code span: on one line, without backticks.
fn plain(text: &str) -> String {
	text.chars().filter(|c| !c.is_control() && *c != '`').collect()
}

impl Report {
	fn of(data: &Value) -> Result<Report, Error> {
		let text = |name: &str| {
			data[name]
				.as_str()
				.map(plain)
				.filter(|text| !text.is_empty())
				.ok_or_else(|| Error::invalid(format!("a schedule's report needs {name}")))
		};
		Ok(Report {
			project: text("project")?,
			pipeline: text("pipeline")?,
			outcome: text("outcome")?,
			at_ms: data["at_ms"].as_u64().unwrap_or_default(),
			run_id: data["run_id"]
				.as_str()
				.filter(|id| {
					id.chars()
						.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
				})
				.map(str::to_string),
		})
	}

	fn title(&self) -> String {
		let title = format!(
			"Scheduled pipeline {} / {} is failing",
			self.project, self.pipeline
		);
		title.chars().take(TITLE_MAX_CHARS).collect()
	}

	/// A link to the run, or to the Pipelines page, which says why there is none. `at` is where
	/// this is installed.
	fn link(&self, at: &Value) -> String {
		let mut base = format!("/{}/-", at["repositoryPath"].as_str().unwrap_or_default());
		if let Some(project) = at["project"]["name"].as_str() {
			base.push_str(&format!("/p/{project}"));
		}
		match &self.run_id {
			Some(run) => format!("[See the run]({base}/x/{CUENV_BUILD}/{run})"),
			None => format!("[See why]({base}/x/{CUENV_BUILD}/pipelines)"),
		}
	}

	fn when(&self) -> String {
		let minutes = self.at_ms / 60_000;
		format!(
			"{} at {:02}:{:02} UTC",
			date(self.at_ms),
			minutes / 60 % 24,
			minutes % 60
		)
	}

	fn failure(&self, at: &Value) -> String {
		let how = match self.outcome.as_str() {
			"failed" => "failed",
			"timed_out" => "ran out of time",
			"infra_error" => "ended because of its machine, not its tasks",
			"report_invalid" => "ended without a valid report",
			"cancelled" => "was cancelled",
			"superseded" => "was replaced by a newer run before it started",
			"not_started" => "could not be started",
			_ => "did not pass",
		};
		format!(
			"The scheduled run of `{} / {}` {how} on {}. {}",
			self.project,
			self.pipeline,
			self.when(),
			self.link(at)
		)
	}

	fn body(&self, at: &Value) -> String {
		format!(
			"{}\n\nThis issue closes when the pipeline passes again. Until then a further failure adds a comment, at most one a day.",
			self.failure(at)
		)
	}

	fn success(&self, at: &Value) -> String {
		format!(
			"`{} / {}` passed on {}. {}",
			self.project,
			self.pipeline,
			self.when(),
			self.link(at)
		)
	}
}

/// Whether `event` is new, and from now on it no longer is.
fn first_time(event: &Event) -> Result<bool, Error> {
	let noted = sql::execute(
		"INSERT INTO schedule_reports (source, seq) VALUES (?, ?)
		 ON CONFLICT (source) DO UPDATE SET seq = excluded.seq WHERE excluded.seq > schedule_reports.seq",
		&params![event.source.as_str(), event.seq],
	)?;
	Ok(noted > 0)
}

/// The open issue of the report's pipeline, and when it last told of a failure.
fn open_issue(report: &Report) -> Result<Option<(Issue, u64)>, Error> {
	let row = sql::first(
		"SELECT number, reported_ms FROM schedule_issues WHERE project = ? AND pipeline = ?",
		&params![report.project.as_str(), report.pipeline.as_str()],
	)?;
	let Some(row) = row else {
		return Ok(None);
	};
	let number = row.int("number").and_then(|n| u32::try_from(n).ok());
	let reported = row.int("reported_ms").and_then(|at| u64::try_from(at).ok());
	let issue = match number {
		Some(number) => store::get(number)?,
		None => None,
	};
	Ok(issue
		.filter(|issue| issue.state == State::Open)
		.map(|issue| (issue, reported.unwrap_or_default())))
}

fn note(report: &Report, number: u32, now: u64) -> Result<(), Error> {
	sql::execute(
		"INSERT INTO schedule_issues (project, pipeline, number, reported_ms) VALUES (?, ?, ?, ?)
		 ON CONFLICT (project, pipeline) DO UPDATE SET number = excluded.number, reported_ms = excluded.reported_ms",
		&params![report.project.as_str(), report.pipeline.as_str(), number, now],
	)?;
	Ok(())
}

pub fn on_event(event: &Event) -> Result<(), Error> {
	let failed = match event.kind.as_str() {
		FAILED => true,
		PASSED => false,
		_ => return Ok(()),
	};
	if !first_time(event)? {
		return Ok(());
	}
	// What another extension emits is under `data`, beside the repository it is about.
	let report = Report::of(&parse_json(&event.data)?["data"])?;
	let at = host::installation();
	let now = host::now_ms();
	match (failed, open_issue(&report)?) {
		(true, None) => {
			let new = NewIssue {
				title: report.title(),
				body: report.body(&at),
				..NewIssue::default()
			};
			let issue = store::create(&new, None, &author())?;
			note(&report, issue.number, now)
		}
		(true, Some((issue, reported))) if now >= reported.saturating_add(COMMENT_EVERY_MS) => {
			store::comment(issue.number, &report.failure(&at), &author())?;
			note(&report, issue.number, now)
		}
		(false, Some((issue, _))) => {
			store::comment(issue.number, &report.success(&at), &author())?;
			store::apply(issue.number, &state_change(State::Closed))?;
			Ok(())
		}
		_ => Ok(()),
	}
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
	use super::*;
	use tartan_ext::serde_json::json;

	fn report(run: Option<&str>) -> Report {
		Report::of(&json!({
			"project": "web", "pipeline": "night`ly", "outcome": "timed_out",
			"at_ms": 1_798_103_700_000_u64, "run_id": run,
		}))
		.unwrap()
	}

	#[test]
	fn a_report_names_the_pipeline_the_time_and_the_run() {
		let at = json!({"repositoryPath": "acme/mono", "project": null});
		assert_eq!(
			report(Some("run_1")).failure(&at),
			"The scheduled run of `web / nightly` ran out of time on 2026-12-24 at 09:15 UTC. [See the run](/acme/mono/-/x/cuenv-build.tartan.rawkode.academy/run_1)"
		);
		let at = json!({"repositoryPath": "acme/mono", "project": {"name": "web", "root": "web"}});
		assert!(report(None)
			.success(&at)
			.ends_with("[See why](/acme/mono/-/p/web/x/cuenv-build.tartan.rawkode.academy/pipelines)"));
		assert_eq!(
			report(None).title(),
			"Scheduled pipeline web / nightly is failing"
		);
		assert!(report(Some("run_1)](x")).run_id.is_none());
	}

	#[test]
	fn a_report_needs_a_pipeline() {
		assert!(Report::of(&json!({"project": "web", "outcome": "failed"})).is_err());
	}

	#[test]
	fn only_cuenv_build_without_a_person_is_named() {
		assert_eq!(reporter_name(&author()).as_deref(), Some("Cuenv Build"));
		let mut other = author();
		other.on_behalf_of = Some("acct_1".into());
		assert_eq!(reporter_name(&other), None);
	}
}
