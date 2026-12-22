//! Pushes repositories to other Git hosts for extensions, with deploy keys the forge makes and
//! keeps. An installation's keys are one secret, `extensions/<installation>/deploy-keys`, so
//! uninstalling deletes them together.
//!
//! The hosts come from repositories' configurations, so before a push the host's name is
//! resolved, private addresses are refused, and SSH connects to the address that was checked.
//! A host the deployment lists in its `mirrors: known_hosts` may be private.

use std::collections::{BTreeMap, HashMap};
use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use anyhow::{Context, Result};
use async_trait::async_trait;
use tartan_atproto::fetch::is_public;
use tartan_config::mirrors::known_hosts_name;
use tartan_forge::{
    KeyOwner, PushMode, PushOutcome, PushReport, RefusalCode, RefusedRef, RemotePush, Remotes,
};
use tokio::sync::Semaphore;
use zeroize::Zeroizing;

use crate::push::{
    Copy, KNOWN_HOSTS, Plan, Pushed, Ssh, explain, hosts_for, included, make_key, public_key,
    push_falling_back,
};
use crate::secrets::SecretStore;

/// Repositories pushed at once.
const PARALLEL: usize = 2;
/// The extension that takes over the deploy keys of the mirrors built into the forge.
const MIRRORS: &str = "mirrors.tartan.rawkode.academy";

/// Private keys by name.
type Keys = BTreeMap<String, Zeroizing<String>>;

/// The forge's [`Remotes`].
pub struct GitRemotes {
    secrets: Arc<dyn SecretStore>,
    /// The deployment's `known_hosts` lines.
    trusted: Vec<String>,
    dir: PathBuf,
    ssh: String,
    slots: Semaphore,
    /// One change of an installation's keys at a time: they share a secret.
    keys: tokio::sync::Mutex<()>,
    /// One push per repository at a time: they share a copy.
    locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
}

fn secret_of(installation_id: &str) -> String {
    format!("extensions/{installation_id}/deploy-keys")
}

/// The host and port of an SSH remote.
fn endpoint(url: &str) -> Option<(String, u16)> {
    let name = known_hosts_name(url)?;
    match name.strip_prefix('[').and_then(|n| n.split_once("]:")) {
        Some((host, port)) => Some((host.to_owned(), port.parse().ok()?)),
        None => Some((name, 22)),
    }
}

fn refused(code: RefusalCode, message: impl Into<String>) -> PushOutcome {
    PushOutcome::Refused {
        code,
        message: message.into(),
    }
}

/// What a push that reached no ref came to.
fn failed(error: &anyhow::Error) -> PushOutcome {
    let message = explain(error);
    let unauthorized = ["Permission denied", "publickey", "denied to", "read only"]
        .iter()
        .any(|sign| message.contains(sign));
    refused(
        if unauthorized {
            RefusalCode::Unauthorized
        } else {
            RefusalCode::Failed
        },
        message,
    )
}

fn report(pushed: Pushed, refs: &BTreeMap<String, String>) -> PushReport {
    PushReport {
        updated: pushed.updated,
        held: pushed
            .confirmed
            .into_iter()
            .filter_map(|name| refs.get(&name).cloned().map(|sha| (name, sha)))
            .collect(),
        deleted: pushed.deleted,
        refused: pushed
            .rejected
            .into_iter()
            .map(|rejected| RefusedRef {
                name: rejected.name,
                code: rejected.code.name().to_owned(),
                reason: rejected.reason,
            })
            .collect(),
        remote: pushed.remote,
    }
}

impl GitRemotes {
    /// Keeps keys in `secrets` and copies of repositories under `state_dir`, trusting the host
    /// keys of the public forges and the deployment's `known_hosts` lines.
    pub fn new(
        secrets: Arc<dyn SecretStore>,
        known_hosts: Vec<String>,
        state_dir: &std::path::Path,
    ) -> Self {
        Self {
            secrets,
            trusted: known_hosts,
            dir: state_dir.join("remotes"),
            ssh: "ssh".to_owned(),
            slots: Semaphore::new(PARALLEL),
            keys: tokio::sync::Mutex::default(),
            locks: Mutex::default(),
        }
    }

    /// Runs `program` instead of `ssh`: tests stand in for an SSH server with it.
    #[must_use]
    pub fn with_ssh(mut self, program: impl Into<String>) -> Self {
        self.ssh = program.into();
        self
    }

    async fn read_keys(&self, installation_id: &str) -> Result<Keys> {
        match self.secrets.get(&secret_of(installation_id)).await? {
            Some(stored) => {
                let keys: BTreeMap<String, String> =
                    serde_json::from_slice(&stored).context("the deploy keys do not parse")?;
                Ok(keys
                    .into_iter()
                    .map(|(name, key)| (name, Zeroizing::new(key)))
                    .collect())
            }
            None => Ok(Keys::new()),
        }
    }

    async fn write_keys(&self, installation_id: &str, keys: &Keys) -> Result<()> {
        let keys: BTreeMap<&str, &str> = keys
            .iter()
            .map(|(name, key)| (name.as_str(), key.as_str()))
            .collect();
        let stored = Zeroizing::new(serde_json::to_vec(&keys)?);
        self.secrets.put(&secret_of(installation_id), &stored).await
    }

    /// The private key `name`: the installation's, or that of the built-in mirror it replaces.
    async fn private_key(&self, owner: &KeyOwner, name: &str) -> Result<Option<Zeroizing<String>>> {
        if let Some(key) = self.read_keys(&owner.installation_id).await?.remove(name) {
            return Ok(Some(key));
        }
        if owner.extension_id != MIRRORS {
            return Ok(None);
        }
        let built_in = format!("mirrors/{}/{name}", owner.repo_id);
        let Some(key) = self.secrets.get(&built_in).await? else {
            return Ok(None);
        };
        let key = std::str::from_utf8(&key).context("the mirror key is not text")?;
        Ok(Some(Zeroizing::new(key.to_owned())))
    }

    /// The private key `name`, kept as the installation's own from now on.
    async fn own_key(&self, owner: &KeyOwner, name: &str) -> Result<Option<Zeroizing<String>>> {
        let _changing = self.keys.lock().await;
        let mut keys = self.read_keys(&owner.installation_id).await?;
        if let Some(key) = keys.get(name) {
            return Ok(Some(key.clone()));
        }
        let Some(key) = self.private_key(owner, name).await? else {
            return Ok(None);
        };
        keys.insert(name.to_owned(), key.clone());
        self.write_keys(&owner.installation_id, &keys).await?;
        Ok(Some(key))
    }

    fn lock(&self, repo_id: &str) -> Arc<tokio::sync::Mutex<()>> {
        self.locks
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(repo_id.to_owned())
            .or_default()
            .clone()
    }

    /// The `known_hosts` lines for `push`'s remote; empty when nothing says what its key is.
    fn host_keys(&self, push: &RemotePush) -> Vec<String> {
        let built_in: Vec<String> = KNOWN_HOSTS.iter().map(|line| (*line).to_owned()).collect();
        let named = push
            .host_key
            .as_ref()
            .zip(known_hosts_name(&push.url))
            .map(|(key, host)| format!("{host} {key}"));
        hosts_for(&built_in, &push.url)
            .into_iter()
            .chain(hosts_for(&self.trusted, &push.url))
            .map(str::to_owned)
            .chain(named)
            .collect()
    }

    /// The public address to connect to, or none when the deployment trusts the host.
    async fn address(&self, url: &str) -> std::result::Result<Option<IpAddr>, PushOutcome> {
        if !hosts_for(&self.trusted, url).is_empty() {
            return Ok(None);
        }
        let Some((host, port)) = endpoint(url) else {
            return Err(refused(
                RefusalCode::Failed,
                format!("{url:?} is not an SSH remote"),
            ));
        };
        let found: Vec<IpAddr> = tokio::net::lookup_host((host.as_str(), port))
            .await
            .map_err(|error| {
                refused(
                    RefusalCode::Failed,
                    format!("{host} could not be found: {error}"),
                )
            })?
            .map(|address| address.ip())
            .collect();
        match found.into_iter().find(|address| is_public(*address)) {
            Some(address) => Ok(Some(address)),
            None => Err(refused(
                RefusalCode::PrivateAddress,
                format!(
                    "{host} has no public address. The deployment can allow it by listing its \
                     host key in forge.cue under mirrors: known_hosts."
                ),
            )),
        }
    }
}

#[async_trait]
impl Remotes for GitRemotes {
    async fn deploy_key(&self, owner: &KeyOwner, name: &str) -> Result<Option<String>> {
        self.private_key(owner, name)
            .await?
            .map(|key| public_key(&key))
            .transpose()
    }

    async fn make_deploy_key(&self, owner: &KeyOwner, name: &str) -> Result<String> {
        if let Some(key) = self.own_key(owner, name).await? {
            return public_key(&key);
        }
        let _changing = self.keys.lock().await;
        let mut keys = self.read_keys(&owner.installation_id).await?;
        if !keys.contains_key(name) {
            keys.insert(name.to_owned(), make_key(&format!("tartan mirror {name}"))?);
            self.write_keys(&owner.installation_id, &keys).await?;
        }
        public_key(&keys[name])
    }

    async fn forget_deploy_keys(&self, installation_id: &str) -> Result<()> {
        let _changing = self.keys.lock().await;
        self.secrets.delete(&secret_of(installation_id)).await
    }

    #[tracing::instrument(name = "remotes.push", skip_all,
        fields(repo_id = %owner.repo_id, url = %push.url, mode = ?push.mode))]
    async fn push(
        &self,
        location: &str,
        owner: &KeyOwner,
        push: &RemotePush,
    ) -> Result<PushOutcome> {
        let Some(key) = self.own_key(owner, &push.deploy_key).await? else {
            return Ok(refused(
                RefusalCode::DeployKeyMissing,
                "There is no deploy key yet: make one and add it to the remote with write access.",
            ));
        };
        let host = known_hosts_name(&push.url).unwrap_or_default();
        let host_keys = self.host_keys(push);
        if host_keys.is_empty() {
            return Ok(refused(
                RefusalCode::HostKeyUnknown,
                format!("The forge does not know {host}'s SSH host key: give it as host_key."),
            ));
        }
        let mut ssh = Ssh::new(&self.ssh, &key, &host_keys.join("\n"))?;
        match self.address(&push.url).await {
            Ok(Some(address)) => ssh = ssh.at(address, &host),
            Ok(None) => {}
            Err(outcome) => return Ok(outcome),
        }

        let lock = self.lock(&owner.repo_id);
        let _pushing = lock.lock().await;
        let _slot = self.slots.acquire().await?;
        let copy = Copy::open(&self.dir, &owner.repo_id).await?;
        copy.fetch(location).await?;
        let all = copy.refs().await?;
        let refs = copy.included(&all, &push.branches).await?;
        // What the repository has but does not push stays as it is on the remote.
        let ours = |name: &str| {
            refs.contains_key(name) || (!all.contains_key(name) && included(&push.branches, name))
        };
        let plan = match push.mode {
            PushMode::FastForward => Plan::plain(&refs),
            PushMode::ForceWithLease => {
                let mut leases = push.leases.clone();
                leases.retain(|name, _| ours(name));
                Plan::leased(&refs, &leases)
            }
            PushMode::Force => match copy.remote_refs(&push.url, &ssh).await {
                Ok(mut remote) => {
                    remote.retain(|name| ours(name));
                    Plan::exact(&refs, &remote)
                }
                Err(error) => return Ok(failed(&error)),
            },
        };
        Ok(
            match push_falling_back(&copy, &push.url, &ssh, &plan).await {
                Ok(pushed) => PushOutcome::Pushed(report(pushed, &refs)),
                Err(error) => failed(&error),
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secrets::ObjectSecrets;

    const HOST_KEY: &str =
        "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl";

    fn secrets() -> Arc<dyn SecretStore> {
        Arc::new(
            ObjectSecrets::new(Arc::new(object_store::memory::InMemory::new()), None)
                .expect("no key"),
        )
    }

    fn remotes(secrets: Arc<dyn SecretStore>) -> GitRemotes {
        GitRemotes::new(
            secrets,
            vec![format!("git.internal {HOST_KEY}")],
            &std::env::temp_dir(),
        )
    }

    fn owner(extension_id: &str) -> KeyOwner {
        KeyOwner {
            installation_id: "one".into(),
            extension_id: extension_id.into(),
            repo_id: "repo".into(),
        }
    }

    fn push(url: &str, host_key: Option<&str>) -> RemotePush {
        RemotePush {
            job: "1".into(),
            deploy_key: "github".into(),
            url: url.into(),
            host_key: host_key.map(str::to_owned),
            mode: PushMode::FastForward,
            branches: vec!["main".into()],
            leases: BTreeMap::new(),
        }
    }

    fn code(outcome: &PushOutcome) -> RefusalCode {
        match outcome {
            PushOutcome::Refused { code, .. } => *code,
            PushOutcome::Pushed(report) => panic!("pushed {report:?}"),
        }
    }

    #[tokio::test]
    async fn keys_are_made_once_read_without_making_and_forgotten_together() {
        let remotes = remotes(secrets());
        let owner = owner(MIRRORS);
        assert_eq!(
            remotes.deploy_key(&owner, "github").await.expect("read"),
            None
        );
        let made = remotes
            .make_deploy_key(&owner, "github")
            .await
            .expect("made");
        assert!(made.starts_with("ssh-ed25519 "), "{made}");
        let again = remotes.make_deploy_key(&owner, "github").await;
        assert_eq!(again.expect("the same"), made);
        let other = remotes.make_deploy_key(&owner, "backup").await;
        assert_ne!(other.expect("another"), made);
        let read = remotes.deploy_key(&owner, "github").await.expect("read");
        assert_eq!(read.as_deref(), Some(made.as_str()));
        remotes.forget_deploy_keys("one").await.expect("forgotten");
        for name in ["github", "backup"] {
            assert_eq!(remotes.deploy_key(&owner, name).await.expect("read"), None);
        }
    }

    #[tokio::test]
    async fn only_mirrors_takes_over_the_built_in_mirrors_keys() {
        let secrets = secrets();
        let key = make_key("tartan mirror github").expect("a key");
        let public = public_key(&key).expect("its public half");
        secrets
            .put("mirrors/repo/github", key.as_bytes())
            .await
            .expect("stored");
        let remotes = remotes(secrets.clone());
        let stranger = remotes.deploy_key(&owner("a.b"), "github").await;
        assert_eq!(stranger.expect("read"), None);
        let mirrors = owner(MIRRORS);
        let read = remotes.deploy_key(&mirrors, "github").await.expect("read");
        assert_eq!(read.as_deref(), Some(public.as_str()));
        let made = remotes.make_deploy_key(&mirrors, "github").await;
        assert_eq!(made.expect("the same key"), public);
        // It is the installation's own now, whatever happens to the old one.
        secrets.delete("mirrors/repo/github").await.expect("gone");
        let read = remotes.deploy_key(&mirrors, "github").await.expect("read");
        assert_eq!(read.as_deref(), Some(public.as_str()));
    }

    #[tokio::test]
    async fn pushes_are_refused_before_anything_is_contacted() {
        let remotes = remotes(secrets());
        let owner = owner(MIRRORS);
        let github = push("git@github.com:acme/web.git", None);
        let outcome = remotes.push("a/b", &owner, &github).await.expect("answer");
        assert_eq!(code(&outcome), RefusalCode::DeployKeyMissing);
        remotes
            .make_deploy_key(&owner, "github")
            .await
            .expect("made");
        for (url, host_key, expected) in [
            (
                "git@git.example.com:a/b.git",
                None,
                RefusalCode::HostKeyUnknown,
            ),
            (
                "git@127.0.0.1:a/b.git",
                Some(HOST_KEY),
                RefusalCode::PrivateAddress,
            ),
            (
                "ssh://git@10.0.0.5:2222/a/b.git",
                Some(HOST_KEY),
                RefusalCode::PrivateAddress,
            ),
        ] {
            let outcome = remotes.push("a/b", &owner, &push(url, host_key)).await;
            assert_eq!(code(&outcome.expect("answer")), expected, "{url}");
        }
    }

    #[tokio::test]
    async fn addresses_are_checked_unless_the_deployment_trusts_the_host() {
        let remotes = remotes(secrets());
        let internal = remotes.address("git@git.internal:a/b.git").await;
        assert_eq!(internal.expect("trusted"), None);
        let public = remotes.address("ssh://git@140.82.121.4/a/b.git").await;
        assert_eq!(
            public.expect("public"),
            Some(IpAddr::from([140, 82, 121, 4]))
        );
    }

    #[test]
    fn host_keys_come_from_the_forge_the_deployment_or_the_configuration() {
        let remotes = remotes(secrets());
        for (url, given, expected) in [
            ("git@codeberg.org:a/b.git", None, 1),
            ("git@git.internal:a/b.git", None, 1),
            ("git@git.example.com:a/b.git", None, 0),
            ("git@git.example.com:a/b.git", Some(HOST_KEY), 1),
        ] {
            assert_eq!(
                remotes.host_keys(&push(url, given)).len(),
                expected,
                "{url}"
            );
        }
        assert_eq!(
            remotes.host_keys(&push(
                "ssh://git@git.example.com:2222/b.git",
                Some(HOST_KEY)
            )),
            [format!("[git.example.com]:2222 {HOST_KEY}")]
        );
    }

    #[test]
    fn a_refused_deploy_key_is_told_from_other_failures() {
        for (message, expected) in [
            (
                "git@github.com: Permission denied (publickey).",
                RefusalCode::Unauthorized,
            ),
            (
                "ERROR: The key you are authenticating with has been marked as read only.",
                RefusalCode::Unauthorized,
            ),
            ("Connection timed out", RefusalCode::Failed),
        ] {
            assert_eq!(code(&failed(&anyhow::anyhow!(message))), expected);
        }
    }
}
