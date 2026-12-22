//! Settings, and what is known of a mirror after its last push.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use tartan_ext::git::PushMode;
use tartan_ext::serde_json::{self, Value};

/// The branch every repository of the forge starts from.
const DEFAULT_BRANCH: &str = "main";
/// A push that has not been answered for this long never will be.
const LOST_MS: u64 = 2 * 60 * 60 * 1000;

/// How a mirror's branches and tags are pushed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Push {
    #[default]
    FastForward,
    ForceWithLease,
    Force,
}

impl Push {
    pub fn mode(self) -> PushMode {
        match self {
            Self::FastForward => PushMode::FastForward,
            Self::ForceWithLease => PushMode::ForceWithLease,
            Self::Force => PushMode::Force,
        }
    }

    /// The setting, and what it means.
    pub fn describe(self) -> (&'static str, &'static str) {
        match self {
            Self::FastForward => (
                "fast-forward",
                "conflicts are rejected, nothing is overwritten",
            ),
            Self::ForceWithLease => (
                "force-with-lease",
                "follows rebases unless the mirror was changed",
            ),
            Self::Force => ("force", "an exact copy, whatever the mirror holds"),
        }
    }
}

/// A mirror's settings.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mirror {
    pub url: String,
    #[serde(default)]
    pub push: Push,
    /// Names, or the start of some followed by `*`.
    #[serde(default)]
    branches: Vec<String>,
    pub host_key: Option<String>,
}

impl Mirror {
    /// The branches it copies: only the default branch unless the settings name some.
    pub fn branches(&self) -> Vec<String> {
        if self.branches.is_empty() {
            vec![DEFAULT_BRANCH.to_owned()]
        } else {
            self.branches.clone()
        }
    }

    /// Whether a change of `ref_name` can matter to it.
    pub fn follows(&self, ref_name: &str) -> bool {
        let Some(branch) = ref_name.strip_prefix("refs/heads/") else {
            return true;
        };
        self.branches()
            .iter()
            .any(|entry| match entry.strip_suffix('*') {
                Some(start) => branch.starts_with(start),
                None => branch == entry,
            })
    }
}

/// The configured mirrors by name, or what is wrong with one. The module's schema refuses such
/// settings, but a repository may spell the installation out without importing it.
pub fn configured(settings: &Value) -> Vec<(String, Result<Mirror, String>)> {
    settings["mirrors"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(name, mirror)| {
            let read = if valid_name(name) {
                serde_json::from_value(mirror.clone()).map_err(|e| format!("mirrors.{name}: {e}"))
            } else {
                Err(format!(
                    "mirrors.{name}: a name has lower case letters, digits and \"-\""
                ))
            };
            (name.clone(), read)
        })
        .collect()
}

fn valid_name(name: &str) -> bool {
    name.len() <= 32
        && name.starts_with(|c: char| c.is_ascii_lowercase())
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// How a mirror fared last.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    /// Never pushed, or waiting for its deploy key.
    #[default]
    Pending,
    /// It has every branch and tag it copies.
    Synced,
    /// It has commits the repository lacks, or refs its mode does not overwrite.
    Diverged,
    /// Its own rules declined something.
    Blocked,
    /// Nothing could be pushed.
    Failed,
}

/// A branch or tag the mirror refused.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Refused {
    #[serde(rename = "ref")]
    pub name: String,
    pub code: String,
    pub reason: String,
}

/// What the host answered to a push (`git.pushed`).
#[derive(Clone, Debug, Default, Deserialize)]
pub struct Answer {
    pub ok: bool,
    #[serde(default)]
    pub updated: usize,
    #[serde(default)]
    pub held: BTreeMap<String, String>,
    #[serde(default)]
    pub deleted: Vec<String>,
    #[serde(default)]
    pub refused: Vec<Refused>,
    #[serde(default)]
    pub remote: Vec<String>,
    #[serde(default)]
    pub code: String,
    #[serde(default)]
    pub message: String,
}

/// What is known of a mirror.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    /// The remote the rest is about.
    pub url: String,
    pub state: State,
    /// When the running push was asked for.
    pub pushing_since: Option<u64>,
    /// Whether something moved since, so that another push has to follow.
    pub again: bool,
    /// When the last push ended.
    pub attempted_ms: Option<u64>,
    /// When the mirror last took everything.
    pub synced_ms: Option<u64>,
    /// How many branches and tags the last push changed.
    pub updated: usize,
    pub refused: Vec<Refused>,
    /// What the mirror printed.
    pub remote: Vec<String>,
    /// Why it is not in step, for a person.
    pub detail: Option<String>,
}

impl Record {
    pub fn new(url: &str) -> Self {
        Self {
            url: url.to_owned(),
            ..Self::default()
        }
    }

    /// Whether a push is running at `now`.
    pub fn pushing(&self, now: u64) -> bool {
        self.pushing_since
            .is_some_and(|since| now.saturating_sub(since) < LOST_MS)
    }

    /// Takes in what came of the running push.
    pub fn answered(&mut self, answer: &Answer, now: u64) {
        self.pushing_since = None;
        self.attempted_ms = Some(now);
        self.updated = answer.updated;
        self.refused.clone_from(&answer.refused);
        self.remote.clone_from(&answer.remote);
        (self.state, self.detail) = outcome(answer);
        if self.state == State::Synced {
            self.synced_ms = Some(now);
        }
    }

    /// Notes that no push could be asked for.
    pub fn failed(&mut self, why: String, now: u64) {
        let answer = Answer {
            message: why,
            ..Answer::default()
        };
        self.answered(&answer, now);
    }
}

fn outcome(answer: &Answer) -> (State, Option<String>) {
    let because = |text: &str| Some(text.to_owned());
    if !answer.ok {
        return match answer.code.as_str() {
            "deploy_key_missing" => (
                State::Pending,
                because("Waiting for a deploy key: create one and add it to the mirror."),
            ),
            "unauthorized" => (
                State::Failed,
                because(
                    "The mirror refused the deploy key. Add it to the mirror with write access.",
                ),
            ),
            _ => (State::Failed, Some(answer.message.clone())),
        };
    }
    if answer.refused.is_empty() {
        (State::Synced, None)
    } else if answer.refused.iter().any(|r| r.code == "declined") {
        (
            State::Blocked,
            because(
                "The mirror's own rules declined the push, such as a ruleset, a protected branch or secret scanning.",
            ),
        )
    } else {
        (
            State::Diverged,
            because("The mirror has commits this repository lacks. They were left as they are."),
        )
    }
}

/// Keeps `confirmed`, the commits a mirror last held, in step with what it answered.
pub fn confirm(confirmed: &mut BTreeMap<String, String>, answer: &Answer) {
    for name in &answer.deleted {
        confirmed.remove(name);
    }
    confirmed.extend(answer.held.clone());
}

#[cfg(test)]
mod tests {
    use super::*;
    use tartan_ext::serde_json::json;

    fn answer(value: Value) -> Answer {
        serde_json::from_value(value).expect("an answer")
    }

    #[test]
    fn a_mirror_needs_only_its_url() {
        let settings = json!({"mirrors": {
            "backup": {"url": "git@gitlab.com:acme/web.git", "push": "force"},
            "github": {"url": "git@github.com:acme/web.git"},
        }});
        let read = configured(&settings);
        let (name, github) = &read[1];
        assert_eq!(name, "github");
        let github = github.as_ref().expect("valid");
        assert_eq!(github.push, Push::FastForward);
        assert_eq!(github.branches(), ["main"]);
        assert!(github.follows("refs/heads/main"));
        assert!(github.follows("refs/tags/v1"));
        assert!(!github.follows("refs/heads/feature"));
        assert_eq!(read[0].1.as_ref().expect("valid").push, Push::Force);
        assert!(configured(&json!({})).is_empty());
    }

    #[test]
    fn named_branches_replace_the_default() {
        let settings = json!({"mirrors": {"github": {
            "url": "git@github.com:acme/web.git", "branches": ["stable", "release/*"]
        }}});
        let (_, read) = configured(&settings).remove(0);
        let mirror = read.expect("valid");
        for (name, expected) in [
            ("refs/heads/stable", true),
            ("refs/heads/release/2", true),
            ("refs/heads/main", false),
        ] {
            assert_eq!(mirror.follows(name), expected, "{name}");
        }
    }

    #[test]
    fn what_is_wrong_names_the_mirror() {
        let settings = json!({"mirrors": {
            "Bad": {"url": "git@github.com:a/b.git"},
            "typo": {"url": "git@github.com:a/b.git", "push": "forced"},
        }});
        for (name, read) in configured(&settings) {
            let problem = read.expect_err("invalid");
            assert!(problem.contains(&format!("mirrors.{name}")), "{problem}");
        }
    }

    #[test]
    fn a_push_decides_the_state() {
        let mut record = Record::new("git@github.com:acme/web.git");
        record.answered(&answer(json!({"ok": true, "updated": 2})), 10);
        assert_eq!((record.state, record.synced_ms), (State::Synced, Some(10)));
        let refused = |code: &str| {
            answer(json!({"ok": true, "refused": [
                {"ref": "refs/heads/main", "code": code, "reason": "no"}
            ]}))
        };
        record.answered(&refused("fetch_first"), 20);
        assert_eq!(record.state, State::Diverged);
        assert_eq!(record.synced_ms, Some(10), "the last time it was in step");
        assert_eq!(record.refused[0].name, "refs/heads/main");
        record.answered(&refused("declined"), 30);
        assert_eq!(record.state, State::Blocked);
        let failed = |code: &str| answer(json!({"ok": false, "code": code, "message": "why"}));
        record.answered(&failed("failed"), 40);
        assert_eq!(record.state, State::Failed);
        assert_eq!(record.detail.as_deref(), Some("why"));
        assert!(record.refused.is_empty());
        record.answered(&failed("deploy_key_missing"), 50);
        assert_eq!(record.state, State::Pending);
    }

    #[test]
    fn a_lost_push_does_not_hold_up_the_next() {
        let record = Record {
            pushing_since: Some(1000),
            ..Record::default()
        };
        assert!(record.pushing(2000));
        assert!(!record.pushing(1000 + LOST_MS));
    }

    #[test]
    fn only_what_the_mirror_confirmed_becomes_a_lease() {
        let mut confirmed: BTreeMap<String, String> = [("kept", "a"), ("gone", "b")]
            .map(|(name, sha)| (name.to_owned(), sha.to_owned()))
            .into();
        let pushed = answer(json!({
            "ok": true, "held": {"new": "c"}, "deleted": ["gone"],
            "refused": [{"ref": "kept", "code": "stale_lease", "reason": "stale info"}],
        }));
        confirm(&mut confirmed, &pushed);
        assert_eq!(json!(confirmed), json!({"kept": "a", "new": "c"}));
    }
}
