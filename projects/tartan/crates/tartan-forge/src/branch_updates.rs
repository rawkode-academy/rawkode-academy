//! Moving a branch for an extension: the request, what came of it, and who carries it out.

use anyhow::{Result, bail};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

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

/// What came of a [`BranchUpdate`].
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
    /// Nothing moved.
    Refused {
        /// Why.
        code: RefusalCode,
        /// The same for a person.
        message: String,
    },
}

/// Why a [`BranchUpdate`] did not land.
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
    /// The Git host refused the push.
    Refused,
    /// The forge could not carry it out.
    Failed,
}

impl BranchOutcome {
    /// The `git.updated` event's data.
    pub(crate) fn event_data(&self, update: &BranchUpdate) -> Value {
        let mut data = json!({
            "job": update.job,
            "target": update.target,
            "source": update.source,
        });
        match self {
            Self::Landed {
                from,
                to,
                source_deleted,
            } => {
                data["ok"] = json!(true);
                data["from"] = json!(from);
                data["to"] = json!(to);
                data["sourceDeleted"] = json!(source_deleted);
            }
            Self::Refused { code, message } => {
                data["ok"] = json!(false);
                data["code"] = json!(code);
                data["message"] = json!(message);
            }
        }
        data
    }
}

/// Carries out branch updates on the Git host.
#[async_trait]
pub trait BranchUpdater: Send + Sync {
    /// Runs `update` in the Git host location `owner/name`. Running it again after it landed
    /// answers [`BranchOutcome::Landed`]. An error means that it may work later.
    async fn run(&self, owner: &str, name: &str, update: &BranchUpdate) -> Result<BranchOutcome>;
}

/// Refuses every update, for processes without a Git host to push to.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoBranchUpdates;

#[async_trait]
impl BranchUpdater for NoBranchUpdates {
    async fn run(&self, _: &str, _: &str, _: &BranchUpdate) -> Result<BranchOutcome> {
        bail!("this forge does not move branches")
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
            refused.event_data(&update),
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
        assert_eq!(landed.event_data(&update)["sourceDeleted"], true);
    }
}
