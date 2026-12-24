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
    /// The pull request it is about. Such a review ends when the pull request has a new commit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pull: Option<u32>,
    /// When the pull request last changed, as far as this review knows.
    #[serde(default)]
    pub pull_ms: u64,
    /// What a rule asks an approval for, in words. None when no rule covers the pull request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub needs: Option<String>,
    /// The approval that a rule asked for, which is what the gate looks at.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval: Option<Approval>,
    /// Why the approved commit wasn't landed right away.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_landed: Option<String>,
}

/// An approval by somebody who holds `reviews.approve`, signed in with a browser.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Approval {
    pub account: String,
    pub at_ms: u64,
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

/// Feedback on a review by its id, or on a pull request at a commit.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Feedback {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub version: u32,
    #[serde(default)]
    pub body: String,
    pub decision: Option<String>,
    pub pull: Option<u32>,
    /// The commit the feedback is about, with `pull`.
    pub sha: Option<String>,
    #[serde(default)]
    pub notes: Vec<Note>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum NoteKind {
    Comment,
    /// The answer to an open decision.
    Answer,
}

/// A comment or an answer with a place: a file, and the headings above the text.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Note {
    pub kind: NoteKind,
    pub body: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub headings: Vec<String>,
    /// The decision that an answer is for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question: Option<String>,
}

const NOTES: usize = 100;
const NOTE_BYTES: usize = 4096;
const NOTES_BYTES: usize = 16384;
const PLACE_BYTES: usize = 1024;

impl Note {
    /// About how much of a page it takes.
    pub fn bytes(&self) -> usize {
        let places = self.path.iter().chain(&self.headings).chain(&self.question);
        self.body.len() + places.map(String::len).sum::<usize>()
    }

    fn validate(&self) -> Result<(), Error> {
        if self.body.trim().is_empty() || self.body.len() > NOTE_BYTES {
            return Err(Error::invalid(format!(
                "a comment or an answer has 1 to {NOTE_BYTES} bytes"
            )));
        }
        let places = self.path.iter().chain(&self.headings).chain(&self.question);
        if self.headings.len() > 6 || places.map(String::len).any(|len| len > PLACE_BYTES) {
            return Err(Error::invalid("that place is too long"));
        }
        if (self.kind == NoteKind::Answer) != self.question.is_some() {
            return Err(Error::invalid("an answer names its question"));
        }
        Ok(())
    }
}

/// How somebody stands towards a review.
#[derive(Clone, Copy, Debug, Default)]
pub struct Standing {
    pub write: bool,
    /// Holds `reviews.approve`.
    pub approver: bool,
    /// Signed in with a browser: a person, as far as a forge can tell.
    pub browser: bool,
}

impl Review {
    /// Why `author` may not give the verdict `decision`, if so. Without a rule it takes the
    /// nominated participant, or an independent writer when nobody is nominated. An approval
    /// that a rule asks for takes a person who holds `reviews.approve`, at a browser, on any
    /// pull request, their own agent's too: with one owner nobody else could.
    pub fn refusal(&self, author: &Author, decision: &str, by: Standing) -> Option<&'static str> {
        let person = author.agent.is_none() && by.browser && by.approver;
        if self.needs.is_some() {
            if person {
                return None;
            }
            if decision == "approve" {
                return Some(if !by.approver {
                    "approving this takes the permission reviews.approve"
                } else {
                    "only a person signed in with a browser can approve this: open the pull request there"
                });
            }
        }
        if let Some(reviewer) = &self.reviewer {
            return (*reviewer != author.account)
                .then_some("only the assigned reviewer can decide this request");
        }
        (author.account == self.requester.account || !by.write)
            .then_some("a different writer must review this request")
    }

    /// A comment never changes a decision. An agent and its owner are one account for
    /// independence checks. Terminal states cannot be reopened by a stale client.
    pub fn apply(
        &mut self,
        op: &str,
        input: &Feedback,
        author: &Author,
        by: Standing,
        now: u64,
    ) -> Result<(), Error> {
        // Feedback on a pull request names its commit, which the caller compared already.
        let same = match self.pull {
            Some(_) if input.pull.is_some() => input.sha.as_deref() == Some(&self.sha),
            _ => self.id == input.id && self.version == input.version,
        };
        if !same || !self.state.active() {
            return Err(Error::conflict(
                "review changed or ended, reload before replying",
            ));
        }
        if input.body.len() > 2048 {
            return Err(Error::invalid("feedback is limited to 2048 bytes"));
        }
        if input.notes.len() > NOTES {
            return Err(Error::invalid(format!(
                "a review holds at most {NOTES} comments and answers"
            )));
        }
        input.notes.iter().try_for_each(Note::validate)?;
        if input.notes.iter().map(Note::bytes).sum::<usize>() > NOTES_BYTES {
            return Err(Error::invalid(
                "that is too much for one review: send it in parts",
            ));
        }
        if op != "decide" && input.decision.is_some() {
            return Err(Error::invalid("only decide can change a verdict"));
        }
        let said = !input.body.trim().is_empty() || !input.notes.is_empty();
        let state = match op {
            "comment" if said => self.state,
            "comment" => return Err(Error::invalid("comment text required")),
            "withdraw" if self.pull.is_some() => {
                return Err(Error::invalid(
                    "the review of a pull request ends with the pull request",
                ));
            }
            "withdraw" if author.account == self.requester.account => State::Withdrawn,
            "withdraw" => return Err(Error::denied("only the requester can withdraw a review")),
            "decide" => {
                let decision = input.decision.as_deref().unwrap_or_default();
                if let Some(refusal) = self.refusal(author, decision, by) {
                    return Err(Error::denied(refusal));
                }
                match decision {
                    "approve" => State::Approved,
                    "request_changes" if said => State::ChangesRequested,
                    _ => return Err(Error::invalid("approve or request changes with a reason")),
                }
            }
            _ => return Err(Error::not_found("review operation")),
        };
        if op == "decide" {
            self.not_landed = None;
            self.approval = (state == State::Approved && self.needs.is_some()).then(|| Approval {
                account: author.account.clone(),
                at_ms: now,
            });
        }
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

    const WRITER: Standing = Standing {
        write: true,
        approver: false,
        browser: true,
    };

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
            pull: None,
            pull_ms: 0,
            needs: None,
            approval: None,
            not_landed: None,
        }
    }

    fn approval() -> Feedback {
        Feedback {
            id: "one".into(),
            version: 1,
            body: String::new(),
            decision: Some("approve".into()),
            pull: None,
            sha: None,
            notes: vec![],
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
            r.apply("decide", &approval(), &agent, WRITER, 2),
            Err(Error::Denied(_))
        ));
        assert!(matches!(
            r.apply("comment", &approval(), &user("bob"), WRITER, 2),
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
            r.apply("decide", &approval(), &bob, Standing::default(), 2),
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
            r.apply("decide", &approval(), &user("carol"), WRITER, 2),
            Err(Error::Denied(_))
        ));
        r.apply("decide", &approval(), &bob, Standing::default(), 2)
            .expect("assigned participant");
        assert_eq!(r.state, State::Approved);
        assert!(r.supersede(&"b".repeat(40), 3));
        assert!(!r.state.active());
    }

    #[test]
    fn no_vote_carries_over_to_the_next_tip_or_resurrects_on_rewind() {
        let mut r = review();
        r.apply("decide", &approval(), &user("bob"), WRITER, 2)
            .expect("approve");
        assert_eq!(r.state, State::Approved);
        assert!(matches!(
            r.apply("decide", &approval(), &user("bob"), WRITER, 3),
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
        assert!(r.apply("decide", &latest, &user("bob"), WRITER, 6).is_err());
    }

    #[test]
    fn comments_keep_the_decision_and_changes_need_an_explanation() {
        let mut r = review();
        let mut input = Feedback {
            decision: Some("request_changes".into()),
            ..approval()
        };
        assert!(r.apply("decide", &input, &user("bob"), WRITER, 2).is_err());
        input.body = "Add a migration".into();
        r.apply("decide", &input, &user("bob"), WRITER, 3)
            .expect("request changes");
        input.version = 2;
        input.decision = None;
        r.apply("comment", &input, &user("alice"), WRITER, 4)
            .expect("comment");
        assert_eq!(r.state, State::ChangesRequested);
        input.version = 3;
        assert!(
            r.apply("withdraw", &input, &user("bob"), WRITER, 5)
                .is_err()
        );
        r.apply("withdraw", &input, &user("alice"), WRITER, 5)
            .expect("withdraw");
        assert_eq!(r.state, State::Withdrawn);
    }

    #[test]
    fn only_a_person_in_a_browser_gives_the_approval_a_rule_asks_for() {
        let owner = Standing {
            write: true,
            approver: true,
            browser: true,
        };
        let covered = || Review {
            pull: Some(118),
            needs: Some("openspec/changes/a/proposal.md".into()),
            // Their agent opened it, under their account.
            requester: Author {
                agent: Some("token:1".into()),
                ..user("alice")
            },
            ..review()
        };
        let on_commit = |sha: &str| Feedback {
            id: String::new(),
            version: 0,
            pull: Some(118),
            sha: Some(sha.into()),
            ..approval()
        };
        let input = on_commit(&"a".repeat(40));
        let agent = Author {
            agent: Some("token:1".into()),
            ..user("alice")
        };
        let terminal = Standing {
            browser: false,
            ..owner
        };
        for (author, by) in [
            (agent, owner),
            (user("alice"), terminal),
            (user("bob"), WRITER),
        ] {
            let mut r = covered();
            assert!(matches!(
                r.apply("decide", &input, &author, by, 2),
                Err(Error::Denied(_))
            ));
            assert_eq!((r.version, r.approval), (1, None));
        }
        let mut r = covered();
        assert!(matches!(
            r.apply(
                "decide",
                &on_commit(&"b".repeat(40)),
                &user("alice"),
                owner,
                2
            ),
            Err(Error::Conflict(_))
        ));
        r.apply("decide", &input, &user("alice"), owner, 2)
            .expect("the owner approves");
        assert_eq!(r.approval.as_ref().map(|a| a.at_ms), Some(2));

        // A comment leaves it, sending it back takes it away.
        let note = Note {
            kind: NoteKind::Answer,
            body: "Yes".into(),
            path: Some("openspec/changes/a/design.md".into()),
            headings: vec!["Open decisions".into()],
            question: Some("Land it too?".into()),
        };
        let mut said = Feedback {
            decision: None,
            notes: vec![note],
            ..on_commit(&"a".repeat(40))
        };
        r.apply("comment", &said, &user("bob"), WRITER, 3)
            .expect("comment");
        assert!(r.approval.is_some());
        said.decision = Some("request_changes".into());
        r.apply("decide", &said, &user("alice"), owner, 4)
            .expect("send back");
        assert_eq!((r.state, &r.approval), (State::ChangesRequested, &None));
        said.notes[0].question = None;
        assert!(matches!(
            r.apply("decide", &said, &user("alice"), owner, 5),
            Err(Error::Invalid(_))
        ));

        // Without a rule it still takes somebody else, and says nothing to the gate.
        let mut r = Review {
            needs: None,
            ..covered()
        };
        assert!(r.apply("decide", &input, &user("alice"), owner, 2).is_err());
        r.apply("decide", &input, &user("bob"), WRITER, 2)
            .expect("another writer");
        assert_eq!((r.state, r.approval), (State::Approved, None));
    }

    #[test]
    fn reviews_from_before_pull_requests_still_read() {
        let old = tartan_ext::serde_json::json!({
            "id": "one", "ref_name": "refs/heads/api", "sha": "a".repeat(40), "title": "API",
            "issue": null, "requester": {"account": "alice", "agent": null}, "reviewer": null,
            "state": "approved", "version": 2, "updated_ms": 1,
        });
        let review: Review = tartan_ext::serde_json::from_value(old).expect("readable");
        assert_eq!((review.pull, review.approval), (None, None));
    }
}
