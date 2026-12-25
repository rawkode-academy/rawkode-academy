//! The work queue follows Issues, retaining independent planning data and run evidence.

use serde::{Deserialize, Serialize};
use tartan_ext::{Actor, Error, context};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Who {
    pub account: String,
    pub agent: Option<String>,
}

impl Who {
    pub fn of(actor: Option<&Actor>) -> Result<Self, Error> {
        let (account, agent) = context::attribution(actor)?;
        Ok(Self {
            account: account.into(),
            agent: agent.map(String::from),
        })
    }

    /// Different agents on one account cannot take over one another's work. A signed-in
    /// person can release the work of an agent they own.
    pub fn can_release(&self, other: &Who) -> bool {
        self == other || (self.agent.is_none() && self.account == other.account)
    }
}

#[derive(Debug, Copy, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Priority {
    Urgent,
    #[default]
    Normal,
    Later,
}

impl Priority {
    pub fn label(self) -> &'static str {
        match self {
            Self::Urgent => "urgent",
            Self::Normal => "normal",
            Self::Later => "later",
        }
    }
}

#[derive(Debug, Copy, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    Check,
    Staging,
    Production,
}

impl Stage {
    pub fn label(self) -> &'static str {
        match self {
            Self::Check => "check",
            Self::Staging => "staging",
            Self::Production => "production",
        }
    }
}

#[derive(Debug, Copy, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Success,
    Failure,
    RolledBack,
}

impl Outcome {
    pub fn label(self) -> &'static str {
        match self {
            Self::Success => "success",
            Self::Failure => "failure",
            Self::RolledBack => "rolled back",
        }
    }
}

/// This is evidence supplied by a writer. It never initiates a deployment.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Evidence {
    pub stage: Stage,
    pub outcome: Outcome,
    pub sha: String,
    pub url: String,
}

impl Evidence {
    pub fn validate(&self) -> Result<(), Error> {
        if self.stage == Stage::Check && self.outcome == Outcome::RolledBack {
            return Err(Error::invalid("a check cannot be rolled back"));
        }
        if !matches!(self.sha.len(), 40 | 64)
            || self
                .sha
                .bytes()
                .any(|b| !matches!(b,b'a'..=b'f'|b'0'..=b'9'))
            || self.sha.bytes().all(|b| b == b'0')
        {
            return Err(Error::invalid("a full commit id is required"));
        }
        let host = self
            .url
            .strip_prefix("https://")
            .and_then(|s| s.split('/').next())
            .unwrap_or_default();
        if self.url.len() > 512
            || host.is_empty()
            || host.starts_with('.')
            || host.ends_with('.')
            || host.contains("..")
            || !host
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
            || self
                .url
                .chars()
                .any(|c| c.is_whitespace() || c.is_control() || c == '\\')
        {
            return Err(Error::invalid(
                "use a public HTTPS run link without credentials",
            ));
        }
        Ok(())
    }

    pub fn key(&self) -> String {
        format!("{}:{}", self.stage.label(), self.url)
    }
}

#[derive(Debug, Deserialize)]
pub struct Issue {
    pub number: u32,
    pub title: String,
    pub state: String,
    pub version: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Work {
    pub number: u32,
    pub version: u32,
    pub issue_version: u32,
    pub title: String,
    pub open: bool,
    pub priority: Priority,
    pub milestone: String,
    pub blocker: String,
    pub owner: Option<Who>,
    pub check: Option<Evidence>,
    pub staging: Option<Evidence>,
    pub production: Option<Evidence>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Target {
    pub number: u32,
    pub version: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    pub number: u32,
    pub version: u32,
    pub priority: Priority,
    pub milestone: String,
    pub blocker: String,
}

impl Work {
    /// Versions on the source stream and this installation's work log are independent.
    pub fn sync(&mut self, issue: Issue) -> bool {
        if self.issue_version >= issue.version {
            return false;
        }
        self.number = issue.number;
        self.issue_version = issue.version;
        self.title = issue.title;
        self.open = issue.state == "open";
        if !self.open {
            self.owner = None;
        }
        self.version += 1;
        true
    }

    pub fn rank(&self) -> u64 {
        let priority = match self.priority {
            Priority::Urgent => 2,
            Priority::Normal => 1,
            Priority::Later => 0,
        };
        (priority << 32) | u64::from(self.number)
    }

    pub fn shipped(&self) -> bool {
        self.production
            .as_ref()
            .is_some_and(|e| e.outcome == Outcome::Success)
    }

    pub fn require(&self, version: u32, open: bool) -> Result<(), Error> {
        if self.version != version {
            return Err(Error::conflict("work changed, fetch the latest version"));
        }
        if open && !self.open {
            return Err(Error::conflict("issue is closed"));
        }
        Ok(())
    }

    pub fn plan(&mut self, plan: Plan) -> Result<(), Error> {
        self.require(plan.version, true)?;
        let valid = |s: &str, limit| s.len() <= limit && !s.chars().any(char::is_control);
        if !valid(&plan.milestone, 80) || !valid(&plan.blocker, 240) {
            return Err(Error::invalid(
                "use a one-line milestone (80 bytes) and blocker (240 bytes)",
            ));
        }
        self.priority = plan.priority;
        self.milestone = plan.milestone.trim().into();
        self.blocker = plan.blocker.trim().into();
        self.version += 1;
        Ok(())
    }

    pub fn assign(&mut self, version: u32, who: &Who, claim: bool) -> Result<(), Error> {
        self.require(version, true)?;
        match (claim, &self.owner) {
            (true, None) => self.owner = Some(who.clone()),
            (true, Some(_)) => return Err(Error::conflict("work is already claimed")),
            (false, Some(owner)) if who.can_release(owner) => self.owner = None,
            (false, Some(_)) => {
                return Err(Error::denied(
                    "only the claimant or its account can release work",
                ));
            }
            (false, None) => return Err(Error::conflict("work is not claimed")),
        }
        self.version += 1;
        Ok(())
    }

    pub fn record(&mut self, version: u32, evidence: Evidence) -> Result<(), Error> {
        // CI can finish after the issue closes. A report must not reopen the issue.
        self.require(version, false)?;
        evidence.validate()?;
        let slot = match evidence.stage {
            Stage::Check => &mut self.check,
            Stage::Staging => &mut self.staging,
            Stage::Production => &mut self.production,
        };
        *slot = Some(evidence);
        self.version += 1;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn issue(version: u32, state: &str) -> Issue {
        Issue {
            number: 7,
            title: "Release mobile".into(),
            version,
            state: state.into(),
        }
    }
    fn who(agent: Option<&str>) -> Who {
        Who {
            account: "alice".into(),
            agent: agent.map(String::from),
        }
    }
    fn evidence(stage: Stage, outcome: Outcome) -> Evidence {
        Evidence {
            stage,
            outcome,
            sha: "f".repeat(40),
            url: "https://ci.example/run/7".into(),
        }
    }

    #[test]
    fn stale_snapshots_and_claim_races_do_not_displace_the_claimant() {
        let mut w = Work::default();
        w.sync(issue(2, "open"));
        w.assign(1, &who(Some("a")), true).expect("claim");
        assert!(!w.sync(issue(1, "closed")));
        assert!(w.assign(1, &who(Some("b")), true).is_err());
        // Rereading a conflict supplies a new version, never a takeover.
        assert!(w.assign(2, &who(Some("b")), true).is_err());
        assert!(w.assign(2, &who(Some("a")), true).is_err());
        assert_eq!(w.version, 2);
        assert_eq!(w.owner, Some(who(Some("a"))));
        assert!(w.assign(2, &who(Some("b")), false).is_err());
        w.assign(2, &who(None), false).expect("human can release");
        w.assign(3, &who(Some("b")), true).expect("claim again");
        assert!(w.sync(issue(3, "closed")));
        assert_eq!(w.owner, None);
        assert!(w.assign(5, &who(None), true).is_err());
        assert!(w.sync(issue(4, "open")));
        assert_eq!(w.owner, None);
    }

    #[test]
    fn reports_are_commit_specific_and_rollback_changes_the_production_state() {
        let mut w = Work::default();
        w.sync(issue(1, "closed"));
        w.record(1, evidence(Stage::Check, Outcome::Success))
            .expect("check");
        assert!(!w.shipped());
        w.record(2, evidence(Stage::Production, Outcome::Success))
            .expect("deploy");
        assert!(w.shipped());
        assert!(
            w.record(2, evidence(Stage::Staging, Outcome::Failure))
                .is_err()
        );
        w.record(3, evidence(Stage::Production, Outcome::RolledBack))
            .expect("revert");
        assert!(!w.shipped());
        assert!(!w.open);
    }

    #[test]
    fn rejects_invalid_evidence_and_credentials() {
        assert!(
            evidence(Stage::Check, Outcome::RolledBack)
                .validate()
                .is_err()
        );
        let mut e = evidence(Stage::Staging, Outcome::Failure);
        for bad in [
            "javascript:bad",
            "https://user:secret@ci.example/run",
            "https:///domain",
            "https://host\\path",
        ] {
            e.url = bad.into();
            assert!(e.validate().is_err());
        }
    }

    #[test]
    fn priority_sorts_before_recency() {
        let urgent = Work {
            priority: Priority::Urgent,
            number: 1,
            ..Work::default()
        };
        let recent = Work {
            priority: Priority::Normal,
            number: u32::MAX,
            ..Work::default()
        };
        assert!(urgent.rank() > recent.rank());
    }
}
