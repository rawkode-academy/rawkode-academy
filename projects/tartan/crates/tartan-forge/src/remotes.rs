//! Pushing a repository to other Git hosts for an extension: the request, what came of it, and
//! who keeps the deploy keys and runs the push.

use std::collections::BTreeMap;

use anyhow::{Result, bail};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::branch_updates::RefusalCode;

/// What a push does with refs that do not simply move forward.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PushMode {
    /// The remote rejects them; nothing on it is overwritten or deleted.
    FastForward,
    /// They are rewritten or deleted while the remote holds what the push's leases say.
    ForceWithLease,
    /// The remote's refs become the repository's, whatever it holds.
    Force,
}

/// A push of branches and their tags to a remote, as the extension actor keeps it until it is done.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemotePush {
    /// The extension's name for it.
    pub job: String,
    /// The installation's deploy key to sign in with.
    pub deploy_key: String,
    /// The remote, over SSH.
    pub url: String,
    /// The remote's public host key, for a host the forge does not know.
    pub host_key: Option<String>,
    /// How refs are pushed.
    pub mode: PushMode,
    /// The branches to push: names, or the start of some followed by `*`.
    pub branches: Vec<String>,
    /// Per ref, the commit the remote last confirmed.
    pub leases: BTreeMap<String, String>,
}

/// What a remote took of a [`RemotePush`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PushReport {
    /// How many refs changed on the remote.
    pub updated: usize,
    /// The refs the remote now holds as the repository does, with their commits.
    pub held: BTreeMap<String, String>,
    /// The refs deleted on the remote.
    pub deleted: Vec<String>,
    /// The refs it refused.
    pub refused: Vec<RefusedRef>,
    /// What it printed.
    pub remote: Vec<String>,
}

/// A ref a remote refused.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RefusedRef {
    /// The full ref.
    #[serde(rename = "ref")]
    pub name: String,
    /// `fetch_first`, `non_fast_forward`, `stale_lease`, `declined` or `other`.
    pub code: String,
    /// Git's reason.
    pub reason: String,
}

/// What came of a [`RemotePush`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PushOutcome {
    /// The remote answered, though it may have refused some refs.
    Pushed(PushReport),
    /// Nothing was pushed.
    Refused {
        /// Why.
        code: RefusalCode,
        /// The same for a person.
        message: String,
    },
}

impl PushOutcome {
    /// The data of the `git.pushed` event for `job`.
    pub(crate) fn event_data(&self, job: &str) -> Value {
        match self {
            Self::Pushed(report) => {
                let mut data = json!(report);
                data["job"] = json!(job);
                data["ok"] = json!(true);
                data
            }
            Self::Refused { code, message } => {
                json!({"job": job, "ok": false, "code": code, "message": message})
            }
        }
    }
}

/// Whose deploy keys are meant.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyOwner {
    /// The installation.
    pub installation_id: String,
    /// Its extension.
    pub extension_id: String,
    /// Its repository.
    pub repo_id: String,
}

/// Keeps installations' deploy keys and pushes repositories to other Git hosts.
#[async_trait]
pub trait Remotes: Send + Sync {
    /// The public half of the deploy key `name`, if there is one. Never makes one.
    async fn deploy_key(&self, owner: &KeyOwner, name: &str) -> Result<Option<String>>;

    /// Makes the deploy key `name` unless it exists, and returns its public half.
    async fn make_deploy_key(&self, owner: &KeyOwner, name: &str) -> Result<String>;

    /// Deletes every deploy key of an installation.
    async fn forget_deploy_keys(&self, installation_id: &str) -> Result<()>;

    /// Pushes the Git host location `owner/name`. An error means that it may work later.
    async fn push(
        &self,
        location: &str,
        owner: &KeyOwner,
        push: &RemotePush,
    ) -> Result<PushOutcome>;
}

/// Refuses every push, for processes that reach no other Git host.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoRemotes;

#[async_trait]
impl Remotes for NoRemotes {
    async fn deploy_key(&self, _: &KeyOwner, _: &str) -> Result<Option<String>> {
        Ok(None)
    }

    async fn make_deploy_key(&self, _: &KeyOwner, _: &str) -> Result<String> {
        bail!("this forge keeps no deploy keys")
    }

    async fn forget_deploy_keys(&self, _: &str) -> Result<()> {
        Ok(())
    }

    async fn push(&self, _: &str, _: &KeyOwner, _: &RemotePush) -> Result<PushOutcome> {
        bail!("this forge does not push to other Git hosts")
    }
}
