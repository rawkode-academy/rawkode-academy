//! A pull request and what may happen to it.

use serde::{Deserialize, Serialize};
use tartan_ext::git;
use tartan_ext::{Actor, Error, context};

use crate::checks::Required;

/// A merge that has not been answered for this long may be asked for again.
const MERGE_STALE_MS: u64 = 60 * 60 * 1000;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Author {
    pub account: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
}

impl Author {
    pub fn of(actor: Option<&Actor>) -> Result<Self, Error> {
        let (account, agent) = context::attribution(actor)?;
        Ok(Self {
            account: account.into(),
            agent: agent.map(String::from),
        })
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Draft,
    Open,
    /// The host has been asked to land it and has not answered.
    Merging,
    Merged,
    Closed,
}

impl State {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Draft => "draft",
            Self::Open => "open",
            Self::Merging => "merging",
            Self::Merged => "merged",
            Self::Closed => "closed",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Strategy {
    #[default]
    Rebase,
    Squash,
    FastForward,
}

impl Strategy {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Rebase => "rebase",
            Self::Squash => "squash",
            Self::FastForward => "fast_forward",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Rebase => "Rebase and merge",
            Self::Squash => "Squash and merge",
            Self::FastForward => "Fast-forward",
        }
    }

    pub fn of_host(self) -> git::Strategy {
        match self {
            Self::Rebase => git::Strategy::Rebase,
            Self::Squash => git::Strategy::Squash,
            Self::FastForward => git::Strategy::FastForward,
        }
    }
}

/// The installation's settings (`cue/pulls.cue`).
#[derive(Clone, Debug, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub base: String,
    pub strategies: Vec<Strategy>,
    pub delete_branch: bool,
    pub protected: Vec<String>,
    /// What must pass before a pull request lands on a protected branch.
    pub checks: Vec<Required>,
    pub admins_may_push: bool,
}

/// A ref the forge asks about before it moves.
#[derive(Deserialize)]
struct Change {
    #[serde(rename = "ref")]
    ref_name: String,
}

#[derive(Deserialize)]
struct RefUpdate {
    changes: Vec<Change>,
}

impl Settings {
    pub fn protects(&self, branch: &str) -> bool {
        self.protected.iter().any(|name| name == branch)
    }

    /// Why the refs of the gate's `input` may not move, if they may not. The forge does not ask
    /// about what this extension lands itself.
    pub fn refusal(&self, input: &str, admin: bool) -> Result<Option<String>, Error> {
        if admin && self.admins_may_push {
            return Ok(None);
        }
        let update: RefUpdate =
            tartan_ext::serde_json::from_str(input).map_err(|e| Error::invalid(e.to_string()))?;
        Ok(update
            .changes
            .iter()
            .filter_map(|change| change.ref_name.strip_prefix("refs/heads/"))
            .find(|branch| self.protects(branch))
            .map(|branch| format!("{branch} only takes pull requests: push a branch and open one")))
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            base: "main".into(),
            strategies: vec![Strategy::Rebase, Strategy::Squash],
            delete_branch: true,
            protected: Vec::new(),
            checks: Vec::new(),
            admins_may_push: true,
        }
    }
}

/// Why the last attempt to land it did not.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Problem {
    /// The host's code: `conflict`, `target_moved`, …
    pub code: String,
    pub message: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Pull {
    pub number: u32,
    pub state: State,
    pub title: String,
    pub body: String,
    pub author: Author,
    /// Short branch names.
    pub base: String,
    pub head: String,
    /// The base's commit when it was opened, and when it landed.
    pub base_sha: String,
    /// The head's commit now, and for good once it landed or closed.
    pub head_sha: String,
    pub created_ms: u64,
    pub updated_ms: u64,
    /// The host's job while merging.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<Problem>,
    /// The commit the base moved to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merged_sha: Option<String>,
    /// Who landed it. None when a push did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merged_by: Option<Author>,
}

pub fn heads(branch: &str) -> String {
    format!("refs/heads/{branch}")
}

fn check_title(title: &str) -> Result<String, Error> {
    let title = title.trim();
    if title.is_empty() || title.len() > 256 || title.chars().any(char::is_control) {
        return Err(Error::invalid("title must be one line of 1 to 256 bytes"));
    }
    Ok(title.into())
}

fn check_body(body: &str) -> Result<String, Error> {
    if body.len() > 65_536 {
        return Err(Error::invalid("body must be at most 65536 bytes"));
    }
    Ok(body.trim().into())
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Open {
    pub head: String,
    pub base: Option<String>,
    pub title: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub draft: bool,
}

/// A draft as the forge's `pull.drafted` event tells it.
#[derive(Debug, Deserialize)]
pub struct Drafted {
    number: u32,
    author: String,
    title: String,
    body: String,
    base: String,
    head: String,
    base_sha: String,
    head_sha: String,
    /// When it was opened, if that was before the event.
    opened_ms: Option<u64>,
}

impl Drafted {
    pub fn pull(self, announced_ms: u64) -> Pull {
        let at = self.opened_ms.unwrap_or(announced_ms);
        Pull {
            number: self.number,
            state: State::Draft,
            title: self.title,
            body: self.body,
            author: Author {
                account: self.author,
                agent: None,
            },
            base: self.base,
            head: self.head,
            base_sha: self.base_sha,
            head_sha: self.head_sha,
            created_ms: at,
            updated_ms: at,
            job: None,
            problem: None,
            merged_sha: None,
            merged_by: None,
        }
    }
}

/// The branches of a new pull request, resolved.
pub struct Tips {
    pub base: String,
    pub head: String,
}

impl Open {
    pub fn pull(self, base: String, tips: Tips, author: Author, at: u64) -> Result<Pull, Error> {
        if base == self.head {
            return Err(Error::invalid("a branch cannot land on itself"));
        }
        if tips.base == tips.head {
            return Err(Error::invalid("both branches are at the same commit"));
        }
        Ok(Pull {
            number: 0,
            state: if self.draft {
                State::Draft
            } else {
                State::Open
            },
            title: check_title(&self.title)?,
            body: check_body(&self.body)?,
            author,
            base,
            head: self.head,
            base_sha: tips.base,
            head_sha: tips.head,
            created_ms: at,
            updated_ms: at,
            job: None,
            problem: None,
            merged_sha: None,
            merged_by: None,
        })
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Edit {
    pub number: u32,
    pub title: Option<String>,
    pub body: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Merge {
    pub number: u32,
    pub strategy: Option<Strategy>,
    /// The head commit the caller looked at.
    pub expected_head: Option<String>,
    /// The squash commit's message.
    pub message: Option<String>,
    pub delete_branch: Option<bool>,
}

impl Pull {
    pub fn edit(&mut self, edit: &Edit) -> Result<bool, Error> {
        let title = edit.title.as_deref().map(check_title).transpose()?;
        let body = edit.body.as_deref().map(check_body).transpose()?;
        let before = (self.title.clone(), self.body.clone());
        if let Some(title) = title {
            self.title = title;
        }
        if let Some(body) = body {
            self.body = body;
        }
        Ok(before != (self.title.clone(), self.body.clone()))
    }

    fn refuse(&self, what: &str) -> Error {
        Error::conflict(format!(
            "#{} is {} and cannot be {what}",
            self.number,
            self.state.as_str()
        ))
    }

    /// `ready`, `draft`, `close` or `reopen`. A closed one is reopened once its branch is known
    /// to exist, which the caller sees to.
    pub fn step(&mut self, op: &str) -> Result<(), Error> {
        self.state = match (op, self.state) {
            ("ready", State::Draft) | ("reopen", State::Closed) => State::Open,
            ("draft", State::Open) => State::Draft,
            ("close", State::Draft | State::Open) => State::Closed,
            ("ready", _) => return Err(self.refuse("marked ready")),
            ("draft", _) => return Err(self.refuse("made a draft")),
            ("reopen", _) => return Err(self.refuse("reopened")),
            _ => return Err(self.refuse("closed")),
        };
        self.problem = None;
        Ok(())
    }

    /// Whether landing it may be asked for now.
    pub fn mergeable(&self, now: u64) -> Result<(), Error> {
        match self.state {
            State::Open => Ok(()),
            State::Merging if now.saturating_sub(self.updated_ms) > MERGE_STALE_MS => Ok(()),
            State::Draft => Err(Error::conflict(format!(
                "#{} is a draft: mark it ready first",
                self.number
            ))),
            _ => Err(self.refuse("merged")),
        }
    }

    /// The squash commit's message: the title with the number, and the description.
    pub fn squash_message(&self) -> String {
        let mut message = format!("{} (#{})", self.title, self.number);
        if !self.body.is_empty() {
            message.push_str("\n\n");
            message.push_str(&self.body);
        }
        message
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pull(state: State) -> Pull {
        let open = Open {
            head: "topic".into(),
            base: None,
            title: " Add letters ".into(),
            body: "Both.\n".into(),
            draft: false,
        };
        let tips = Tips {
            base: "a".repeat(40),
            head: "b".repeat(40),
        };
        let author = Author {
            account: "acct_1".into(),
            agent: None,
        };
        let mut pull = open.pull("main".into(), tips, author, 1).expect("valid");
        pull.number = 7;
        pull.state = state;
        pull
    }

    #[test]
    fn a_protected_branch_takes_pull_requests_only() {
        let mut settings = Settings {
            protected: vec!["main".into()],
            ..Settings::default()
        };
        let refused = |settings: &Settings, name: &str, admin: bool| {
            let input =
                format!(r#"{{"changes":[{{"ref":"refs/heads/topic"}},{{"ref":"{name}"}}]}}"#);
            settings.refusal(&input, admin).expect("valid").is_some()
        };
        assert!(refused(&settings, "refs/heads/main", false));
        assert!(!refused(&settings, "refs/heads/main", true));
        assert!(!refused(&settings, "refs/heads/maintenance", false));
        assert!(!refused(&settings, "refs/tags/main", false));
        settings.admins_may_push = false;
        assert!(refused(&settings, "refs/heads/main", true));
        assert!(settings.refusal("{}", false).is_err());
    }

    #[test]
    fn a_draft_from_core_keeps_its_number_and_time() {
        let drafted: Drafted = tartan_ext::serde_json::from_value(tartan_ext::serde_json::json!({
            "number": 9, "author": "acct_1", "title": "Add letters", "body": "",
            "base": "main", "head": "topic", "opened_ms": 5,
            "base_sha": "a".repeat(40), "head_sha": "b".repeat(40),
        }))
        .expect("the event's data");
        let pull = drafted.pull(8);
        assert_eq!(
            (pull.number, pull.state, pull.created_ms),
            (9, State::Draft, 5)
        );
    }

    #[test]
    fn text_is_trimmed_and_checked() {
        let mut pull = pull(State::Open);
        assert_eq!(pull.squash_message(), "Add letters (#7)\n\nBoth.");
        let edit = |title: &str| Edit {
            number: 7,
            title: Some(title.into()),
            body: None,
        };
        assert!(pull.edit(&edit("two\nlines")).is_err());
        assert!(!pull.edit(&edit("Add letters")).expect("valid"));
        assert!(pull.edit(&edit("Add digits")).expect("valid"));
        assert_eq!(pull.title, "Add digits");
    }

    #[test]
    fn states_change_only_where_they_may() {
        for (from, op, to) in [
            (State::Draft, "ready", Some(State::Open)),
            (State::Open, "draft", Some(State::Draft)),
            (State::Draft, "close", Some(State::Closed)),
            (State::Open, "close", Some(State::Closed)),
            (State::Closed, "reopen", Some(State::Open)),
            (State::Open, "ready", None),
            (State::Merging, "close", None),
            (State::Merging, "draft", None),
            (State::Merged, "close", None),
            (State::Merged, "reopen", None),
        ] {
            let mut pull = pull(from);
            match to {
                Some(to) => {
                    pull.step(op).expect("allowed");
                    assert_eq!(pull.state, to);
                }
                None => assert!(pull.step(op).is_err(), "{from:?} {op}"),
            }
        }
    }

    #[test]
    fn only_an_open_or_forgotten_merge_can_start() {
        assert!(pull(State::Open).mergeable(2).is_ok());
        assert!(pull(State::Draft).mergeable(2).is_err());
        assert!(pull(State::Merging).mergeable(2).is_err());
        assert!(pull(State::Merging).mergeable(2 + MERGE_STALE_MS).is_ok());
        assert!(pull(State::Merged).mergeable(u64::MAX).is_err());
    }

    #[test]
    fn settings_default_field_by_field() {
        let settings: Settings =
            tartan_ext::serde_json::from_str(r#"{"strategies":["squash"]}"#).expect("valid");
        assert_eq!(settings.strategies, [Strategy::Squash]);
        assert_eq!(settings.base, "main");
        assert!(settings.delete_branch);
    }
}
