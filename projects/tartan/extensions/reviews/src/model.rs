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
    /// Only this account may decide an assigned review. Unassigned reviews need a writer.
    pub reviewer: Option<String>,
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
    pub reviewer: Option<String>,
}

pub fn valid_sha(sha: &str) -> bool {
    matches!(sha.len(), 40 | 64)
        && sha
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        && sha.bytes().any(|b| b != b'0')
}

impl Request {
    pub fn validate(&self, requester: &Author) -> Result<(), Error> {
        if let Some(account) = self.reviewer.as_deref() {
            if !tartan_ext::account::is_account_id(account) {
                return Err(Error::invalid("choose a forge account as reviewer"));
            }
            if account == requester.account {
                return Err(Error::denied(
                    "choose a different account to review this change",
                ));
            }
        }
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
    /// The host requires participation. Only the nominated participant may decide.
    /// Without a nomination, require an independent writer as before.
    pub fn can_decide(&self, author: &Author, write: bool) -> bool {
        author.account != self.requester.account
            && self
                .reviewer
                .as_ref()
                .map_or(write, |id| *id == author.account)
    }

    /// A comment never changes a decision. An agent and its owner are one account for
    /// independence checks. Terminal states cannot be reopened by a stale client.
    pub fn apply(
        &mut self,
        op: &str,
        input: &Feedback,
        author: &Author,
        write: bool,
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
            "decide" if !self.can_decide(author, write) => {
                return Err(Error::denied(if self.reviewer.is_some() {
                    "only the assigned reviewer can decide this request"
                } else {
                    "a different writer must review this request"
                }));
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
            reviewer: None,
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
            r.apply("decide", &approval(), &agent, true, 2),
            Err(Error::Denied(_))
        ));
        assert!(matches!(
            r.apply("comment", &approval(), &user("bob"), true, 2),
            Err(Error::Invalid(_))
        ));
        assert_eq!(r.state, State::Pending);
        assert_eq!(r.version, 1);
    }

    #[test]
    fn nomination_is_exclusive_and_unassigned_reviews_require_write() {
        let mut r = review();
        let bob = user("acct_01jdzx3v6q8k9m2n4p5r7s8t9w");
        assert!(matches!(
            r.apply("decide", &approval(), &bob, false, 2),
            Err(Error::Denied(_))
        ));
        let mut draft = Request {
            ref_name: r.ref_name.clone(),
            sha: r.sha.clone(),
            title: r.title.clone(),
            issue: None,
            reviewer: Some(bob.account.clone()),
        };
        assert!(draft.validate(&bob).is_err());
        draft.validate(&r.requester).expect("another reviewer");
        r.reviewer = draft.reviewer.take();
        draft.reviewer = Some("@someone".into());
        assert!(draft.validate(&r.requester).is_err());
        assert!(matches!(
            r.apply("decide", &approval(), &user("carol"), true, 2),
            Err(Error::Denied(_))
        ));
        r.apply("decide", &approval(), &bob, false, 2)
            .expect("assigned participant");
        assert_eq!(r.state, State::Approved);
        assert!(r.supersede(&"b".repeat(40), 3));
        assert!(!r.state.active());
    }

    #[test]
    fn no_vote_carries_over_to_the_next_tip_or_resurrects_on_rewind() {
        let mut r = review();
        r.apply("decide", &approval(), &user("bob"), true, 2)
            .expect("approve");
        assert_eq!(r.state, State::Approved);
        assert!(matches!(
            r.apply("decide", &approval(), &user("bob"), true, 3),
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
        assert!(r.apply("decide", &latest, &user("bob"), true, 6).is_err());
    }

    #[test]
    fn comments_keep_the_decision_and_changes_need_an_explanation() {
        let mut r = review();
        let mut input = Feedback {
            decision: Some("request_changes".into()),
            ..approval()
        };
        assert!(r.apply("decide", &input, &user("bob"), true, 2).is_err());
        input.body = "Add a migration".into();
        r.apply("decide", &input, &user("bob"), true, 3)
            .expect("request changes");
        input.version = 2;
        input.decision = None;
        r.apply("comment", &input, &user("alice"), true, 4)
            .expect("comment");
        assert_eq!(r.state, State::ChangesRequested);
        input.version = 3;
        assert!(r.apply("withdraw", &input, &user("bob"), true, 5).is_err());
        r.apply("withdraw", &input, &user("alice"), true, 5)
            .expect("withdraw");
        assert_eq!(r.state, State::Withdrawn);
    }
}
