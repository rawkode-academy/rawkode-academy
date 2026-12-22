//! Moving a branch or creating a tag for an extension: the request, what came of it, and who
//! carries it out. Pushes to other Git hosts ([`crate::remotes`]) wait in the same queue.

use anyhow::{Result, bail};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::remotes::{PushOutcome, RemotePush};

/// How the source's commits reach the target.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BranchStrategy {
    /// The target moves to the source, or not at all.
    FastForward,
    /// The source's commits are replayed on the target unless it already fast-forwards.
    Rebase,
    /// One commit with the source's changes.
    Squash,
}

/// One branch update an extension asked for, as the extension actor keeps it until it is done.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BranchUpdate {
    /// The extension's name for it.
    pub job: String,
    /// The full ref of the branch to move.
    pub target: String,
    /// The commit the target must still be at.
    pub expected_target: String,
    /// The full ref of the branch whose commits land.
    pub source: String,
    /// The commit the source must still be at.
    pub expected_source: String,
    /// How they land.
    pub strategy: BranchStrategy,
    /// The squash commit's message.
    pub message: Option<String>,
    /// Whether the same push deletes the source branch.
    pub delete_source: bool,
    /// The account the push is recorded for.
    pub principal: String,
    /// When it was asked for. New commits carry this committer date, so running the same update
    /// again makes the same commits and finds that they already landed.
    pub at_ms: i64,
}

/// A tag an extension asked for, kept like a [`BranchUpdate`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TagCreation {
    /// The extension's name for it.
    pub job: String,
    /// The full ref of the tag.
    pub name: String,
    /// The commit it names.
    pub commit: String,
    /// The message of an annotated tag; without one the tag is a plain ref.
    pub message: Option<String>,
    /// The account the push is recorded for.
    pub principal: String,
    /// When it was asked for, and the tag's date.
    pub at_ms: i64,
}

/// What an extension asked the forge to do with the repository's refs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum RefRequest {
    /// Move a branch.
    Update(BranchUpdate),
    /// Create a tag.
    Tag(TagCreation),
    /// Push the repository to another Git host.
    Push(RemotePush),
}

impl RefRequest {
    /// The extension's name for it.
    pub fn job(&self) -> &str {
        match self {
            Self::Update(update) => &update.job,
            Self::Tag(tag) => &tag.job,
            Self::Push(push) => &push.job,
        }
    }

    /// The full ref it is about, or the remote a push goes to.
    pub fn target(&self) -> &str {
        match self {
            Self::Update(update) => &update.target,
            Self::Tag(tag) => &tag.name,
            Self::Push(push) => &push.url,
        }
    }

    /// The type of the event that tells the extension what came of it.
    pub(crate) fn event_kind(&self) -> &'static str {
        match self {
            Self::Update(_) => "git.updated",
            Self::Tag(_) => "git.tagged",
            Self::Push(_) => "git.pushed",
        }
    }

    /// That event's data.
    pub(crate) fn event_data(&self, outcome: &BranchOutcome) -> Value {
        let mut data = match self {
            Self::Update(update) => json!({
                "job": update.job,
                "target": update.target,
                "source": update.source,
            }),
            Self::Tag(tag) => json!({"job": tag.job, "name": tag.name, "commit": tag.commit}),
            Self::Push(push) => json!({"job": push.job}),
        };
        match outcome {
            BranchOutcome::Landed {
                from,
                to,
                source_deleted,
            } => {
                data["ok"] = json!(true);
                data["from"] = json!(from);
                data["to"] = json!(to);
                data["sourceDeleted"] = json!(source_deleted);
            }
            BranchOutcome::Tagged => data["ok"] = json!(true),
            BranchOutcome::Pushed(outcome) => data = outcome.event_data(self.job()),
            BranchOutcome::Refused { code, message } => {
                data["ok"] = json!(false);
                data["code"] = json!(code);
                data["message"] = json!(message);
            }
        }
        data
    }
}

/// What came of a [`RefRequest`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BranchOutcome {
    /// The target moved, or a run before this one had moved it.
    Landed {
        /// The target before.
        from: String,
        /// The commit that landed.
        to: String,
        /// Whether the source branch was deleted.
        source_deleted: bool,
    },
    /// The tag exists at its commit, made by this run or by one before it.
    Tagged,
    /// A push to another Git host ran, or was refused.
    Pushed(PushOutcome),
    /// Nothing moved.
    Refused {
        /// Why.
        code: RefusalCode,
        /// The same for a person.
        message: String,
    },
}

/// Why a [`RefRequest`] was not carried out.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RefusalCode {
    /// The target is no longer at the expected commit.
    TargetMoved,
    /// The source is no longer at the expected commit.
    SourceMoved,
    /// The changes do not apply to the target.
    Conflict,
    /// The target has commits the source lacks.
    NotFastForward,
    /// The source has merge commits, which cannot be replayed one by one.
    MergeCommits,
    /// The target already has every change.
    Empty,
    /// The tag already names something else.
    TagExists,
    /// The repository does not have the commit to tag.
    CommitMissing,
    /// The configuration names no remote on that host.
    EgressDenied,
    /// The remote's host is on a private network.
    PrivateAddress,
    /// Nothing says which host key the remote has.
    HostKeyUnknown,
    /// The installation has no such deploy key.
    DeployKeyMissing,
    /// The remote does not accept the deploy key.
    Unauthorized,
    /// The Git host refused the push.
    Refused,
    /// The forge could not carry it out.
    Failed,
}

/// Moves branches and creates tags on the Git host.
#[async_trait]
pub trait BranchUpdater: Send + Sync {
    /// Runs `update` in the Git host location `owner/name`. Running it again after it landed
    /// answers [`BranchOutcome::Landed`]. An error means that it may work later.
    async fn run(&self, owner: &str, name: &str, update: &BranchUpdate) -> Result<BranchOutcome>;

    /// Creates `tag` in the Git host location `owner/name`. Running it again after it was
    /// created answers [`BranchOutcome::Tagged`]. An error means that it may work later.
    async fn tag(&self, owner: &str, name: &str, tag: &TagCreation) -> Result<BranchOutcome>;
}

/// Refuses every update, for processes without a Git host to push to.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoBranchUpdates;

#[async_trait]
impl BranchUpdater for NoBranchUpdates {
    async fn run(&self, _: &str, _: &str, _: &BranchUpdate) -> Result<BranchOutcome> {
        bail!("this forge does not move branches")
    }

    async fn tag(&self, _: &str, _: &str, _: &TagCreation) -> Result<BranchOutcome> {
        bail!("this forge does not create tags")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_name_the_job_and_the_reason() {
        let update = BranchUpdate {
            job: "1".into(),
            target: "refs/heads/main".into(),
            expected_target: "a".repeat(40),
            source: "refs/heads/topic".into(),
            expected_source: "b".repeat(40),
            strategy: BranchStrategy::Rebase,
            message: None,
            delete_source: false,
            principal: "acct_1".into(),
            at_ms: 0,
        };
        let refused = BranchOutcome::Refused {
            code: RefusalCode::TargetMoved,
            message: "main moved".into(),
        };
        assert_eq!(
            RefRequest::Update(update.clone()).event_data(&refused),
            json!({
                "job": "1", "target": "refs/heads/main", "source": "refs/heads/topic",
                "ok": false, "code": "target_moved", "message": "main moved",
            })
        );
        let landed = BranchOutcome::Landed {
            from: "a".into(),
            to: "c".into(),
            source_deleted: true,
        };
        assert_eq!(
            RefRequest::Update(update).event_data(&landed)["sourceDeleted"],
            true
        );
    }

    #[test]
    fn stored_requests_are_told_apart() {
        let tag = RefRequest::Tag(TagCreation {
            job: "1".into(),
            name: "refs/tags/v1".into(),
            commit: "a".repeat(40),
            message: None,
            principal: "acct_1".into(),
            at_ms: 0,
        });
        let stored = serde_json::to_string(&tag).expect("JSON");
        let read: RefRequest = serde_json::from_str(&stored).expect("read back");
        assert_eq!(read, tag);
        assert_eq!(tag.event_kind(), "git.tagged");
        assert_eq!(
            tag.event_data(&BranchOutcome::Tagged),
            json!({"job": "1", "name": "refs/tags/v1", "commit": "a".repeat(40), "ok": true})
        );
        // As updates were stored before there were tags.
        let update = r#"{"job":"2","target":"refs/heads/main","expected_target":"a",
            "source":"refs/heads/topic","expected_source":"b","strategy":"rebase",
            "message":null,"delete_source":false,"principal":"acct_1","at_ms":0}"#;
        let read: RefRequest = serde_json::from_str(update).expect("an update");
        assert!(matches!(read, RefRequest::Update(_)));
    }
}
