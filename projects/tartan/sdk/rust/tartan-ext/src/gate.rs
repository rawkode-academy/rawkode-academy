//! Gate decisions: `allow`, `advise` or `veto`, with
//! line annotations. A gate that saw a truncated input and still scanned the
//! whole change says so with [`Decision::full_scan`]; otherwise the kernel
//! applies the gate's `onTruncated` (veto by default for `ref.advance`).

use crate::{GateDecision, Verdict};
use serde_json::json;

/// One annotated line of a change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Annotation {
	pub path: String,
	pub line: u32,
	pub text: String,
}

/// A decision under construction.
#[derive(Clone, Debug)]
pub struct Decision {
	verdict: Verdict,
	message: String,
	annotations: Vec<Annotation>,
	full_scan: bool,
	hosts: Option<Vec<String>>,
	tags: Vec<serde_json::Value>,
	runs: Option<serde_json::Map<String, serde_json::Value>>,
}

/// What an answer to `ci.select` says about one run.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RunNeed {
	/// Whether it needs a machine. `None` leaves that to others.
	pub answer: Option<Need>,
	/// Why, shown on the run.
	pub message: String,
	/// What the answer is based on, which the run keeps: at most 4 KiB of JSON.
	pub evidence: serde_json::Value,
}

/// Whether a run needs a machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Need {
	/// Nothing the run reads has changed since its baseline.
	NothingToDo,
	/// It has to run.
	Machine,
}

/// The kernel's limits (`GateDecisionSchema`): a longer message or more
/// annotations would make the decision invalid, so they are cut here.
pub const MESSAGE_MAX_CHARS: usize = 2000;
pub const ANNOTATIONS_MAX: usize = 200;
pub const ANNOTATION_TEXT_MAX_CHARS: usize = 500;

fn cut(text: &str, max: usize) -> String {
	text.chars().take(max).collect()
}

impl Decision {
	pub fn new(verdict: Verdict, message: impl Into<String>) -> Self {
		Decision {
			verdict,
			message: message.into(),
			annotations: Vec::new(),
			full_scan: false,
			hosts: None,
			tags: Vec::new(),
			runs: None,
		}
	}
	pub fn allow(message: impl Into<String>) -> Self {
		Decision::new(Verdict::Allow, message)
	}
	pub fn advise(message: impl Into<String>) -> Self {
		Decision::new(Verdict::Advise, message)
	}
	pub fn veto(message: impl Into<String>) -> Self {
		Decision::new(Verdict::Veto, message)
	}
	pub fn annotate(mut self, path: impl Into<String>, line: u32, text: impl Into<String>) -> Self {
		self.annotations.push(Annotation {
			path: path.into(),
			line,
			text: text.into(),
		});
		self
	}
	/// For `ci.start`: the hosts the run may reach besides those every run may, as full domain
	/// names or `*.` and one. Such a decision carries no line annotations.
	pub fn hosts(mut self, hosts: impl IntoIterator<Item = String>) -> Self {
		self.hosts = Some(hosts.into_iter().collect());
		self
	}
	/// For `ci.start`, with [`Decision::hosts`]: the tags, each as an image relative to the
	/// repository's path and a tag, that the run moves to its images once it passed on the default
	/// branch.
	pub fn release_tags(mut self, tags: impl IntoIterator<Item = (String, String)>) -> Self {
		let tags = tags.into_iter();
		self.tags = tags
			.map(|(image, tag)| json!({ "image": image, "tag": tag }))
			.collect();
		self
	}
	/// For `ci.select`: what it says about each run, by the run's id. A run it leaves out has no
	/// answer. Such a decision carries no line annotations.
	pub fn runs(mut self, runs: impl IntoIterator<Item = (String, RunNeed)>) -> Self {
		let said = runs.into_iter().map(|(run_id, need)| {
			let answer = need.answer.map(|answer| match answer {
				Need::NothingToDo => "nothing_to_do",
				Need::Machine => "machine",
			});
			let said = json!({
				"answer": answer,
				"message": need.message,
				"evidence": need.evidence,
			});
			(run_id, said)
		});
		self.runs = Some(said.collect());
		self
	}
	/// The gate scanned the whole change although its input was truncated.
	pub fn full_scan(mut self, full: bool) -> Self {
		self.full_scan = full;
		self
	}
	pub fn build(self) -> GateDecision {
		let annotations: Vec<serde_json::Value> = self
			.annotations
			.iter()
			.take(ANNOTATIONS_MAX)
			.map(|a| {
				json!({
					"path": a.path,
					"line": a.line,
					"text": cut(&a.text, ANNOTATION_TEXT_MAX_CHARS),
				})
			})
			.collect();
		GateDecision {
			verdict: self.verdict,
			message: cut(&self.message, MESSAGE_MAX_CHARS),
			annotations: match (self.hosts, self.runs) {
				(Some(hosts), _) if self.tags.is_empty() => json!({ "hosts": hosts }),
				(Some(hosts), _) => json!({ "hosts": hosts, "tags": self.tags }),
				(None, Some(runs)) => json!({ "runs": runs }),
				(None, None) => serde_json::Value::Array(annotations),
			}
			.to_string(),
			full_scan: self.full_scan,
		}
	}
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
	use super::*;

	#[test]
	fn builds_annotations_as_a_json_array() {
		let d = Decision::veto("no")
			.annotate("a.env", 3, "key")
			.full_scan(true)
			.build();
		assert!(matches!(d.verdict, Verdict::Veto));
		assert!(d.full_scan);
		let parsed: serde_json::Value = serde_json::from_str(&d.annotations).unwrap();
		assert_eq!(parsed, json!([{ "path": "a.env", "line": 3, "text": "key" }]));
	}

	#[test]
	fn a_run_takes_its_hosts_along() {
		let built = Decision::allow("").hosts(["api.example.com".to_owned()]).build();
		assert_eq!(built.annotations, r#"{"hosts":["api.example.com"]}"#);
	}

	#[test]
	fn a_release_takes_its_tags_along() {
		let built = Decision::allow("")
			.hosts([])
			.release_tags([("gitops".to_owned(), "release".to_owned())])
			.build();
		let parsed: serde_json::Value = serde_json::from_str(&built.annotations).unwrap();
		assert_eq!(
			parsed,
			json!({ "hosts": [], "tags": [{ "image": "gitops", "tag": "release" }] })
		);
	}

	#[test]
	fn a_selection_says_what_each_run_needs() {
		let need = RunNeed {
			answer: Some(Need::NothingToDo),
			message: "nothing changed".to_owned(),
			evidence: json!({ "manifest": "abc" }),
		};
		let built = Decision::allow("").runs([("run_1".to_owned(), need)]).build();
		let parsed: serde_json::Value = serde_json::from_str(&built.annotations).unwrap();
		assert_eq!(
			parsed,
			json!({ "runs": { "run_1": {
				"answer": "nothing_to_do",
				"message": "nothing changed",
				"evidence": { "manifest": "abc" },
			} } })
		);
	}

	#[test]
	fn cuts_to_the_kernel_limits() {
		let mut d = Decision::allow("x".repeat(3000));
		for i in 0..250 {
			d = d.annotate("p", i, "y".repeat(600));
		}
		let built = d.build();
		assert_eq!(built.message.chars().count(), MESSAGE_MAX_CHARS);
		let parsed: Vec<serde_json::Value> = serde_json::from_str(&built.annotations).unwrap();
		assert_eq!(parsed.len(), ANNOTATIONS_MAX);
		assert_eq!(
			parsed[0]["text"].as_str().unwrap().len(),
			ANNOTATION_TEXT_MAX_CHARS
		);
		assert!(built.annotations.contains("\"line\":0"));
	}

	#[test]
	fn empty_annotations_are_an_empty_array() {
		assert_eq!(Decision::allow("ok").build().annotations, "[]");
	}
}
