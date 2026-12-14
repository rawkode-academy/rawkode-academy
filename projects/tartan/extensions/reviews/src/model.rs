//! Review decisions are always tied to one account, branch and immutable tip.

use serde::{Deserialize, Serialize};
use tartan_ext::{Actor, Error, context};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Author {
    pub account: String,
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
    Pending,
    Approved,
    ChangesRequested,
    Withdrawn,
    Superseded,
}

impl State {
    pub fn label(self) -> &'static str {
        match self {
            Self::Pending => "Pending",
            Self::Approved => "Approved",
            Self::ChangesRequested => "Changes requested",
            Self::Withdrawn => "Withdrawn",
            Self::Superseded => "Superseded",
        }
    }

    pub fn active(self) -> bool {
        !matches!(self, Self::Withdrawn | Self::Superseded)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Review {
    pub id: String,
    pub ref_name: String,
    pub sha: String,
    pub title: String,
    pub issue: Option<u32>,
    pub requester: Author,
    pub state: State,
    pub version: u32,
    pub updated_ms: u64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub ref_name: String,
    pub sha: String,
    pub title: String,
    pub issue: Option<u32>,
}

pub fn valid_sha(sha: &str) -> bool {
    matches!(sha.len(), 40 | 64)
        && sha
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        && sha.bytes().any(|b| b != b'0')
}

impl Request {
    pub fn validate(&self) -> Result<(), Error> {
        if !self.ref_name.starts_with("refs/heads/")
            || self.ref_name.len() > 512
            || !valid_sha(&self.sha)
        {
            return Err(Error::invalid(
                "a full branch ref and commit id are required",
            ));
        }
        if self.title.trim().is_empty()
            || self.title.len() > 160
            || self.title.chars().any(char::is_control)
        {
            return Err(Error::invalid("title must be one line of 1 to 160 bytes"));
        }
        if self.issue == Some(0) {
            return Err(Error::invalid("issue must be a positive number"));
        }
        Ok(())
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Feedback {
    pub id: String,
    pub version: u32,
    #[serde(default)]
    pub body: String,
    pub decision: Option<String>,
}

impl Review {
    /// A comment never changes a decision. An agent and its owner are one account for
    /// independence checks. Terminal states cannot be reopened by a stale client.
    pub fn apply(
        &mut self,
        op: &str,
        input: &Feedback,
        author: &Author,
        now: u64,
    ) -> Result<(), Error> {
        if self.id != input.id || self.version != input.version || !self.state.active() {
            return Err(Error::conflict(
                "review changed or ended, reload before replying",
            ));
        }
        if input.body.len() > 2048 {
            return Err(Error::invalid("feedback is limited to 2048 bytes"));
        }
        if op != "decide" && input.decision.is_some() {
            return Err(Error::invalid("only decide can change a verdict"));
        }
        let state = match op {
            "comment" if !input.body.trim().is_empty() => self.state,
            "comment" => return Err(Error::invalid("comment text required")),
            "withdraw" if author.account == self.requester.account => State::Withdrawn,
            "withdraw" => return Err(Error::denied("only the requester can withdraw a review")),
            "decide" if author.account == self.requester.account => {
                return Err(Error::denied(
                    "a different account must review this request",
                ));
            }
            "decide" => match input.decision.as_deref() {
                Some("approve") => State::Approved,
                Some("request_changes") if !input.body.trim().is_empty() => State::ChangesRequested,
                _ => return Err(Error::invalid("approve or request changes with a reason")),
            },
            _ => return Err(Error::not_found("review operation")),
        };
        self.state = state;
        self.version += 1;
        self.updated_ms = now;
        Ok(())
    }

    pub fn supersede(&mut self, tip: &str, now: u64) -> bool {
        if !self.state.active() || self.sha == tip {
            return false;
        }
        self.state = State::Superseded;
        self.version += 1;
        self.updated_ms = now;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn user(name: &str) -> Author {
        Author {
            account: name.into(),
            agent: None,
        }
    }

    fn review() -> Review {
        Review {
            id: "one".into(),
            sha: "a".repeat(40),
            ref_name: "refs/heads/api".into(),
            title: "API contract".into(),
            issue: Some(2),
            requester: user("alice"),
            state: State::Pending,
            version: 1,
            updated_ms: 1,
        }
    }

    fn approval() -> Feedback {
        Feedback {
            id: "one".into(),
            version: 1,
            body: String::new(),
            decision: Some("approve".into()),
        }
    }

    #[test]
    fn an_agent_cannot_approve_for_the_requester_or_smuggle_a_decision_in_a_comment() {
        let agent = Author {
            agent: Some("token:1".into()),
            ..user("alice")
        };
        let mut r = review();
        assert!(matches!(
            r.apply("decide", &approval(), &agent, 2),
            Err(Error::Denied(_))
        ));
        assert!(matches!(
            r.apply("comment", &approval(), &user("bob"), 2),
            Err(Error::Invalid(_))
        ));
        assert_eq!(r.state, State::Pending);
        assert_eq!(r.version, 1);
    }

    #[test]
    fn no_vote_carries_over_to_the_next_tip_or_resurrects_on_rewind() {
        let mut r = review();
        r.apply("decide", &approval(), &user("bob"), 2)
            .expect("approve");
        assert_eq!(r.state, State::Approved);
        assert!(matches!(
            r.apply("decide", &approval(), &user("bob"), 3),
            Err(Error::Conflict(_))
        ));
        assert!(!r.supersede(&"a".repeat(40), 3));
        assert!(r.supersede(&"b".repeat(40), 4));
        assert!(!r.supersede(&"a".repeat(40), 5));
        assert_eq!(r.state, State::Superseded);
        assert_eq!(r.version, 3);
        let latest = Feedback {
            version: 3,
            ..approval()
        };
        assert!(r.apply("decide", &latest, &user("bob"), 6).is_err());
    }

    #[test]
    fn comments_keep_the_decision_and_changes_need_an_explanation() {
        let mut r = review();
        let mut input = Feedback {
            decision: Some("request_changes".into()),
            ..approval()
        };
        assert!(r.apply("decide", &input, &user("bob"), 2).is_err());
        input.body = "Add a migration".into();
        r.apply("decide", &input, &user("bob"), 3)
            .expect("request changes");
        input.version = 2;
        input.decision = None;
        r.apply("comment", &input, &user("alice"), 4)
            .expect("comment");
        assert_eq!(r.state, State::ChangesRequested);
        input.version = 3;
        assert!(r.apply("withdraw", &input, &user("bob"), 5).is_err());
        r.apply("withdraw", &input, &user("alice"), 5)
            .expect("withdraw");
        assert_eq!(r.state, State::Withdrawn);
    }
}
