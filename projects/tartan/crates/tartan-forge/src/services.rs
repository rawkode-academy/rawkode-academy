use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use anyhow::{Result, anyhow};
use async_trait::async_trait;

use tartan_atproto::resolver::VerifyingResolver;
use tartan_config::deployment::{CiDeploymentConfig, IdentityRef, Readers};

use crate::Extensions;
use crate::ci::RunnerBackend;
use crate::clock::Clock;
use crate::git_objects::{Conflicts, JjCommit, SearchResult};
use crate::proof_cache::{ProofCache, installed_proof_cache};

/// Repository lifecycle and addressing operations on a Git host.
#[async_trait]
pub trait GitRepoAdmin: Send + Sync {
    /// Creates the repository `owner/name`; creating one that exists succeeds.
    async fn create_repo(&self, owner: &str, name: &str) -> Result<()>;

    /// Deletes the repository `owner/name` and everything stored for it.
    async fn delete_repo(&self, owner: &str, name: &str) -> Result<()>;

    /// The URL of `owner/name` on the Git host itself.
    fn clone_url(&self, owner: &str, name: &str) -> String;

    /// The credential the forge holds for forwarding pushes on a person's behalf.
    fn forwarding_token(&self) -> Option<String> {
        None
    }

    /// Optional local object cache directory for fetch negotiation.
    fn local_objects(&self, _owner: &str, _name: &str) -> Option<PathBuf> {
        None
    }
}

/// Tree and blob reads on a Git host.
#[async_trait]
pub trait GitTreeReader: Send + Sync {
    /// The entries of directory `path` (`""` for root) in commit `rev` of `owner/name`.
    async fn list_dir(
        &self,
        owner: &str,
        name: &str,
        rev: &str,
        path: &str,
    ) -> Result<Option<Vec<tartan_config::DirEntry>>>;

    /// The file at `path` in commit `rev` of `owner/name`.
    async fn read_file(
        &self,
        owner: &str,
        name: &str,
        rev: &str,
        path: &str,
    ) -> Result<Option<Vec<u8>>>;

    /// The files of commit `rev` of `owner/name` selected by `wanted`.
    #[allow(clippy::too_many_arguments)]
    async fn files(
        &self,
        owner: &str,
        name: &str,
        rev: &str,
        wanted: for<'p> fn(&'p str) -> bool,
        max_files: usize,
        max_dirs: usize,
        max_bytes: usize,
    ) -> Result<std::collections::BTreeMap<String, String>>;
}

/// Object-graph walks and commit inspection on a Git host.
#[async_trait]
pub trait GitObjectReader: Send + Sync {
    /// Lists and reads new objects introduced by `hidden..new`.
    async fn read_new_objects(
        &self,
        owner: &str,
        name: &str,
        new: &str,
        hidden: &[String],
        limit: usize,
        skip: &(dyn for<'s> Fn(&'s str) -> bool + Send + Sync),
    ) -> Result<crate::Walk>;

    /// Those of `oids`, the most useful first, that a walk can hide without much fetching. The
    /// first is always one of them; the rest are only when they are at hand.
    async fn known_objects(&self, owner: &str, name: &str, oids: &[String]) -> Result<Vec<String>>;

    /// Reads raw commit/tag objects by OID directly from the host's cache when supported.
    /// Returns `Ok(None)` when the host prefers callers to fetch via `read_new_objects`.
    async fn read_objects(
        &self,
        _owner: &str,
        _name: &str,
        _oids: &[String],
    ) -> Result<Option<Vec<crate::RawObject>>> {
        Ok(None)
    }

    /// Whether `ancestor` is `head` or one of its ancestors in `owner/name`.
    async fn is_ancestor(
        &self,
        owner: &str,
        name: &str,
        ancestor: &str,
        head: &str,
    ) -> Result<bool>;

    /// The commits of `range` in `owner/name`, newest first.
    async fn commits(
        &self,
        owner: &str,
        name: &str,
        range: &crate::CommitRange,
    ) -> Result<crate::CommitPage>;

    /// Paths changed since the first parent.
    async fn changed_paths(&self, owner: &str, name: &str, commit: &str) -> Result<Vec<String>>;

    /// Paths `head` changes against the newest commit it shares with `base`.
    async fn compare(
        &self,
        owner: &str,
        name: &str,
        base: &str,
        head: &str,
    ) -> Result<crate::ChangedPaths>;
}

/// Interactive browsing, search, and Jujutsu metadata reads on a Git host.
#[async_trait]
pub trait GitBrowser: Send + Sync {
    /// Reads the Git host's browsing API for `owner/name`.
    async fn browse(
        &self,
        owner: &str,
        name: &str,
        rest: &str,
        query: Option<&str>,
        if_none_match: Option<&str>,
    ) -> Result<BrowseReply>;

    /// Jujutsu commit metadata for `commits` in `owner/name`.
    async fn jj_commits(
        &self,
        owner: &str,
        name: &str,
        commits: &[String],
    ) -> Result<HashMap<String, JjCommit>>;

    /// Unresolved Jujutsu conflicts for `commit` in `owner/name`.
    async fn conflicts(&self, owner: &str, name: &str, commit: &str) -> Result<Conflicts>;

    /// Searches `commit` in `owner/name` for `query`.
    async fn search(
        &self,
        owner: &str,
        name: &str,
        commit: &str,
        query: &str,
    ) -> Result<SearchResult>;
}

/// The service that hosts Git repositories: storage, the wire protocol and ref events.
#[async_trait]
pub trait GitHost: Send + Sync {
    /// Creates the repository `owner/name`; creating one that exists succeeds.
    async fn create_repo(&self, owner: &str, name: &str) -> Result<()>;

    /// Deletes the repository `owner/name` and everything stored for it; deleting one that does
    /// not exist succeeds.
    async fn delete_repo(&self, owner: &str, name: &str) -> Result<()>;

    /// The URL of `owner/name` on the Git host itself. Clients clone at the forge's public URL
    /// instead ([`Services::clone_url`]); this one keeps working for remotes made before.
    fn clone_url(&self, owner: &str, name: &str) -> String;

    /// The credential the forge itself holds for the Git host, which the gateway presents when
    /// it forwards a push on a person's behalf (the Git host trusts it to name the pusher).
    fn forwarding_token(&self) -> Option<String> {
        None
    }

    /// A server-selected object directory that a refresh may borrow for fetch negotiation.
    /// Hosts without a local object cache fall back to a single-branch fetch.
    fn local_objects(&self, _owner: &str, _name: &str) -> Option<PathBuf> {
        None
    }

    /// The entries of directory `path` (`""` for the root) in commit `rev` of `owner/name`, or
    /// `None` if there is no such directory.
    async fn list_dir(
        &self,
        owner: &str,
        name: &str,
        rev: &str,
        path: &str,
    ) -> Result<Option<Vec<tartan_config::DirEntry>>>;

    /// The file at `path` in commit `rev` of `owner/name`, or `None` if there is none.
    async fn read_file(
        &self,
        owner: &str,
        name: &str,
        rev: &str,
        path: &str,
    ) -> Result<Option<Vec<u8>>>;

    /// Lists the objects the update `hidden..new` of `owner/name` introduced and reads those
    /// `skip` does not exclude (design D8, *Reading objects*): the annotated tags `new` names
    /// and the commit they peel to, then every commit reachable from it but not from `hidden`,
    /// newest first, up to `limit` commits. Fails with [`ObjectNotServed`](crate::ObjectNotServed)
    /// when the host no longer serves `new`.
    async fn read_new_objects(
        &self,
        owner: &str,
        name: &str,
        new: &str,
        hidden: &[String],
        limit: usize,
        skip: &(dyn for<'s> Fn(&'s str) -> bool + Send + Sync),
    ) -> Result<crate::Walk>;

    /// Those of `oids`, the most useful first, that a walk can hide without much fetching. The
    /// first is always one of them; the rest are only when they are at hand.
    async fn known_objects(
        &self,
        _owner: &str,
        _name: &str,
        oids: &[String],
    ) -> Result<Vec<String>> {
        Ok(oids.to_vec())
    }

    /// Reads raw commit/tag objects by OID directly when supported (`Ok(None)` falls back to
    /// [`Self::read_new_objects`]).
    async fn read_objects(
        &self,
        _owner: &str,
        _name: &str,
        _oids: &[String],
    ) -> Result<Option<Vec<crate::RawObject>>> {
        Ok(None)
    }

    /// Whether `ancestor` is `head` or one of its ancestors in `owner/name`.
    async fn is_ancestor(
        &self,
        owner: &str,
        name: &str,
        ancestor: &str,
        head: &str,
    ) -> Result<bool>;

    /// The commits of `range` in `owner/name`, newest first. A host without objects refuses.
    async fn commits(
        &self,
        owner: &str,
        name: &str,
        range: &crate::CommitRange,
    ) -> Result<crate::CommitPage> {
        let _ = (owner, name, range);
        anyhow::bail!("this Git host does not list commits")
    }

    /// A read of the Git host's browsing API for `owner/name`: `rest` is the path after the
    /// repository's API base (such as `tree/<sha>/src`), `query` its query string, and
    /// `if_none_match` a revalidation's entity tag. A host without one refuses.
    async fn browse(
        &self,
        owner: &str,
        name: &str,
        rest: &str,
        query: Option<&str>,
        if_none_match: Option<&str>,
    ) -> Result<BrowseReply> {
        let _ = (owner, name, rest, query, if_none_match);
        anyhow::bail!("this Git host has no browsing API")
    }

    /// What Jujutsu recorded in each of `commits` in `owner/name` (change id, conflict), keyed
    /// by commit id; commits Jujutsu did not write are left out. A host that cannot read
    /// commits finds none.
    async fn jj_commits(
        &self,
        owner: &str,
        name: &str,
        commits: &[String],
    ) -> Result<HashMap<String, JjCommit>> {
        let _ = (owner, name, commits);
        Ok(HashMap::new())
    }

    /// The unresolved conflict Jujutsu recorded in `commit` of `owner/name`, path by path.
    async fn conflicts(&self, owner: &str, name: &str, commit: &str) -> Result<Conflicts> {
        let _ = (owner, name, commit);
        anyhow::bail!("this Git host cannot read commits")
    }

    /// Paths changed since the first parent. A rename touches both paths.
    async fn changed_paths(&self, owner: &str, name: &str, commit: &str) -> Result<Vec<String>> {
        let _ = (owner, name, commit);
        anyhow::bail!("this Git host cannot report changed paths")
    }

    /// The paths `head` changes in `owner/name` against the newest commit it shares with
    /// `base`. A host without objects refuses.
    async fn compare(
        &self,
        owner: &str,
        name: &str,
        base: &str,
        head: &str,
    ) -> Result<crate::ChangedPaths> {
        let _ = (owner, name, base, head);
        anyhow::bail!("this Git host does not compare commits")
    }

    /// The paths of `commit` in `owner/name` containing `query`, and the lines of its text
    /// files that do, within the default [`crate::SearchLimits`]. An empty query lists every path.
    async fn search(
        &self,
        owner: &str,
        name: &str,
        commit: &str,
        query: &str,
    ) -> Result<SearchResult> {
        let _ = (owner, name, commit, query);
        anyhow::bail!("this Git host cannot be searched")
    }

    /// The files of commit `rev` of `owner/name` that `wanted` picks by path, with their
    /// contents, failing once there are more than `max_files` or `max_bytes`. Without a faster
    /// way, it walks the tree with [`Self::list_dir`] (at most `max_dirs` directories) and
    /// reads with [`Self::read_file`].
    #[allow(clippy::too_many_arguments)]
    async fn files(
        &self,
        owner: &str,
        name: &str,
        rev: &str,
        wanted: for<'p> fn(&'p str) -> bool,
        max_files: usize,
        max_dirs: usize,
        max_bytes: usize,
    ) -> Result<std::collections::BTreeMap<String, String>> {
        let mut found = std::collections::BTreeMap::new();
        let (mut dirs, mut bytes) = (0_usize, 0_usize);
        let mut pending = std::collections::VecDeque::from([String::new()]);
        while let Some(dir) = pending.pop_front() {
            dirs += 1;
            if dirs > max_dirs {
                anyhow::bail!("more than {max_dirs} directories");
            }
            let Some(entries) = self.list_dir(owner, name, rev, &dir).await? else {
                continue;
            };
            for entry in entries {
                let path = if dir.is_empty() {
                    entry.name.clone()
                } else {
                    format!("{dir}/{}", entry.name)
                };
                if entry.is_dir {
                    // Always descend into subdirectories (bounded by `max_dirs`): `wanted` is a
                    // file predicate and may match any extension or exact filename inside `path`.
                    pending.push_back(path);
                } else if wanted(&path) {
                    let Some(contents) = self.read_file(owner, name, rev, &path).await? else {
                        continue;
                    };
                    bytes += contents.len();
                    if found.len() >= max_files || bytes > max_bytes {
                        anyhow::bail!("more than {max_files} files or {max_bytes} bytes");
                    }
                    let text =
                        String::from_utf8(contents).map_err(|_| anyhow!("{path} is not UTF-8"))?;
                    found.insert(path, text);
                }
            }
        }
        Ok(found)
    }
}

#[async_trait]
impl<T: GitHost + ?Sized> GitHost for Arc<T> {
    async fn create_repo(&self, owner: &str, name: &str) -> Result<()> {
        (**self).create_repo(owner, name).await
    }

    async fn delete_repo(&self, owner: &str, name: &str) -> Result<()> {
        (**self).delete_repo(owner, name).await
    }

    fn clone_url(&self, owner: &str, name: &str) -> String {
        (**self).clone_url(owner, name)
    }

    fn forwarding_token(&self) -> Option<String> {
        (**self).forwarding_token()
    }

    fn local_objects(&self, owner: &str, name: &str) -> Option<PathBuf> {
        (**self).local_objects(owner, name)
    }

    async fn list_dir(
        &self,
        owner: &str,
        name: &str,
        rev: &str,
        path: &str,
    ) -> Result<Option<Vec<tartan_config::DirEntry>>> {
        (**self).list_dir(owner, name, rev, path).await
    }

    async fn read_file(
        &self,
        owner: &str,
        name: &str,
        rev: &str,
        path: &str,
    ) -> Result<Option<Vec<u8>>> {
        (**self).read_file(owner, name, rev, path).await
    }

    async fn known_objects(&self, owner: &str, name: &str, oids: &[String]) -> Result<Vec<String>> {
        (**self).known_objects(owner, name, oids).await
    }

    async fn read_new_objects(
        &self,
        owner: &str,
        name: &str,
        new: &str,
        hidden: &[String],
        limit: usize,
        skip: &(dyn for<'s> Fn(&'s str) -> bool + Send + Sync),
    ) -> Result<crate::Walk> {
        (**self)
            .read_new_objects(owner, name, new, hidden, limit, skip)
            .await
    }

    async fn read_objects(
        &self,
        owner: &str,
        name: &str,
        oids: &[String],
    ) -> Result<Option<Vec<crate::RawObject>>> {
        (**self).read_objects(owner, name, oids).await
    }

    async fn is_ancestor(
        &self,
        owner: &str,
        name: &str,
        ancestor: &str,
        head: &str,
    ) -> Result<bool> {
        (**self).is_ancestor(owner, name, ancestor, head).await
    }

    async fn commits(
        &self,
        owner: &str,
        name: &str,
        range: &crate::CommitRange,
    ) -> Result<crate::CommitPage> {
        (**self).commits(owner, name, range).await
    }

    async fn browse(
        &self,
        owner: &str,
        name: &str,
        rest: &str,
        query: Option<&str>,
        if_none_match: Option<&str>,
    ) -> Result<BrowseReply> {
        (**self)
            .browse(owner, name, rest, query, if_none_match)
            .await
    }

    async fn jj_commits(
        &self,
        owner: &str,
        name: &str,
        commits: &[String],
    ) -> Result<HashMap<String, JjCommit>> {
        (**self).jj_commits(owner, name, commits).await
    }

    async fn conflicts(&self, owner: &str, name: &str, commit: &str) -> Result<Conflicts> {
        (**self).conflicts(owner, name, commit).await
    }

    async fn changed_paths(&self, owner: &str, name: &str, commit: &str) -> Result<Vec<String>> {
        (**self).changed_paths(owner, name, commit).await
    }

    async fn compare(
        &self,
        owner: &str,
        name: &str,
        base: &str,
        head: &str,
    ) -> Result<crate::ChangedPaths> {
        (**self).compare(owner, name, base, head).await
    }

    async fn search(
        &self,
        owner: &str,
        name: &str,
        commit: &str,
        query: &str,
    ) -> Result<SearchResult> {
        (**self).search(owner, name, commit, query).await
    }

    async fn files(
        &self,
        owner: &str,
        name: &str,
        rev: &str,
        wanted: for<'p> fn(&'p str) -> bool,
        max_files: usize,
        max_dirs: usize,
        max_bytes: usize,
    ) -> Result<std::collections::BTreeMap<String, String>> {
        (**self)
            .files(owner, name, rev, wanted, max_files, max_dirs, max_bytes)
            .await
    }
}

#[async_trait]
impl<T: GitHost + ?Sized> GitRepoAdmin for T {
    async fn create_repo(&self, owner: &str, name: &str) -> Result<()> {
        GitHost::create_repo(self, owner, name).await
    }

    async fn delete_repo(&self, owner: &str, name: &str) -> Result<()> {
        GitHost::delete_repo(self, owner, name).await
    }

    fn clone_url(&self, owner: &str, name: &str) -> String {
        GitHost::clone_url(self, owner, name)
    }

    fn forwarding_token(&self) -> Option<String> {
        GitHost::forwarding_token(self)
    }

    fn local_objects(&self, owner: &str, name: &str) -> Option<PathBuf> {
        GitHost::local_objects(self, owner, name)
    }
}

#[async_trait]
impl<T: GitHost + ?Sized> GitTreeReader for T {
    async fn list_dir(
        &self,
        owner: &str,
        name: &str,
        rev: &str,
        path: &str,
    ) -> Result<Option<Vec<tartan_config::DirEntry>>> {
        GitHost::list_dir(self, owner, name, rev, path).await
    }

    async fn read_file(
        &self,
        owner: &str,
        name: &str,
        rev: &str,
        path: &str,
    ) -> Result<Option<Vec<u8>>> {
        GitHost::read_file(self, owner, name, rev, path).await
    }

    async fn files(
        &self,
        owner: &str,
        name: &str,
        rev: &str,
        wanted: for<'p> fn(&'p str) -> bool,
        max_files: usize,
        max_dirs: usize,
        max_bytes: usize,
    ) -> Result<std::collections::BTreeMap<String, String>> {
        GitHost::files(
            self, owner, name, rev, wanted, max_files, max_dirs, max_bytes,
        )
        .await
    }
}

#[async_trait]
impl<T: GitHost + ?Sized> GitObjectReader for T {
    async fn known_objects(&self, owner: &str, name: &str, oids: &[String]) -> Result<Vec<String>> {
        GitHost::known_objects(self, owner, name, oids).await
    }

    async fn read_new_objects(
        &self,
        owner: &str,
        name: &str,
        new: &str,
        hidden: &[String],
        limit: usize,
        skip: &(dyn for<'s> Fn(&'s str) -> bool + Send + Sync),
    ) -> Result<crate::Walk> {
        GitHost::read_new_objects(self, owner, name, new, hidden, limit, skip).await
    }

    async fn read_objects(
        &self,
        owner: &str,
        name: &str,
        oids: &[String],
    ) -> Result<Option<Vec<crate::RawObject>>> {
        GitHost::read_objects(self, owner, name, oids).await
    }

    async fn is_ancestor(
        &self,
        owner: &str,
        name: &str,
        ancestor: &str,
        head: &str,
    ) -> Result<bool> {
        GitHost::is_ancestor(self, owner, name, ancestor, head).await
    }

    async fn commits(
        &self,
        owner: &str,
        name: &str,
        range: &crate::CommitRange,
    ) -> Result<crate::CommitPage> {
        GitHost::commits(self, owner, name, range).await
    }

    async fn changed_paths(&self, owner: &str, name: &str, commit: &str) -> Result<Vec<String>> {
        GitHost::changed_paths(self, owner, name, commit).await
    }

    async fn compare(
        &self,
        owner: &str,
        name: &str,
        base: &str,
        head: &str,
    ) -> Result<crate::ChangedPaths> {
        GitHost::compare(self, owner, name, base, head).await
    }
}

#[async_trait]
impl<T: GitHost + ?Sized> GitBrowser for T {
    async fn browse(
        &self,
        owner: &str,
        name: &str,
        rest: &str,
        query: Option<&str>,
        if_none_match: Option<&str>,
    ) -> Result<BrowseReply> {
        GitHost::browse(self, owner, name, rest, query, if_none_match).await
    }

    async fn jj_commits(
        &self,
        owner: &str,
        name: &str,
        commits: &[String],
    ) -> Result<HashMap<String, JjCommit>> {
        GitHost::jj_commits(self, owner, name, commits).await
    }

    async fn conflicts(&self, owner: &str, name: &str, commit: &str) -> Result<Conflicts> {
        GitHost::conflicts(self, owner, name, commit).await
    }

    async fn search(
        &self,
        owner: &str,
        name: &str,
        commit: &str,
        query: &str,
    ) -> Result<SearchResult> {
        GitHost::search(self, owner, name, commit, query).await
    }
}

/// Changed files in a commit, without retrieving the patch.
pub async fn git_host_changed_paths(owner: &str, name: &str, commit: &str) -> Result<Vec<String>> {
    services()?
        .git_objects()
        .changed_paths(owner, name, commit)
        .await
}

/// Searches `commit` of `owner/name` (see [`crate::git_objects::GitCache::search`]).
pub async fn git_host_search(
    owner: &str,
    name: &str,
    commit: &str,
    query: &str,
) -> Result<SearchResult> {
    services()?
        .git_browser()
        .search(owner, name, commit, query)
        .await
}

/// What the Git host's browsing API answered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BrowseReply {
    /// The HTTP status.
    pub status: u16,
    /// The `Content-Type`.
    pub content_type: Option<String>,
    /// The `Cache-Control`.
    pub cache_control: Option<String>,
    /// The `ETag`.
    pub etag: Option<String>,
    /// The body.
    pub body: Vec<u8>,
}

/// What the actors of this process reach outside the actor system.
#[derive(Clone)]
pub struct Services {
    /// This forge's id. It keys the forge's singleton actors, so several forges can share one
    /// Rivet namespace.
    pub forge_id: String,
    /// Only this immutable repository ID can reconcile the global inventory from main.
    pub inventory_repository: Option<String>,
    /// The Git host.
    pub git_host: Arc<dyn GitHost>,
    /// `TARTAN_PUBLIC_URL`, the browser-facing origin; repositories are cloned under it.
    pub public_url: String,
    /// Extension packages and their runtime.
    pub extensions: Arc<Extensions>,
    /// The forge's clock: [`SystemClock`](crate::SystemClock) in the `tartan` binary.
    pub clock: Arc<dyn Clock>,
    /// The deployment configuration's `owners`. Every runner process reads the same
    /// `TARTAN_CONFIG`, so actors in any pool see the same list.
    pub owners: Vec<IdentityRef>,
    /// The deployment configuration's `readers`.
    pub readers: Readers,
    /// The deployment configuration's `participants`, who also read.
    pub participants: Readers,
    /// The identity resolver, over the fetch-safe client (design D9).
    pub resolver: VerifyingResolver,
    /// The caps the identity actor enforces.
    pub identity_limits: IdentityLimits,
    /// The object store, under the forge's `tartan/` prefix: proof bundles are stored at
    /// `proofs/sha256/<hex>.json`, beside `registry/` and `packages/` (design D8, *Store*).
    pub objects: Arc<dyn object_store::ObjectStore>,
    /// `TARTAN_STATE_DIR`: local state that can be rebuilt, such as the Git object cache.
    pub state_dir: PathBuf,
    /// Carries out the branch updates extensions ask for.
    pub branch_updater: Arc<dyn crate::BranchUpdater>,
    /// Keeps extensions' deploy keys and pushes repositories to other Git hosts for them.
    pub remotes: Arc<dyn crate::Remotes>,
    /// Native CI runner backend (`DisabledRunnerBackend` when CI execution is disabled).
    pub ci_runner: Arc<dyn RunnerBackend>,
    /// Optional native CI deployment configuration from `TARTAN_CONFIG` (`ci:` block).
    pub ci_config: Option<CiDeploymentConfig>,
}

/// Caps the identity actor enforces (design D4, *Route classes*). The `tartan` binary always
/// uses [`IdentityLimits::default`], the values of the design; tests lower them so a cap can be
/// reached quickly.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IdentityLimits {
    /// The most untracked records one DID may withdraw in advance.
    pub pre_withdrawn_per_did: u64,
    /// The most `pre_withdrawn` rows forge-wide.
    pub pre_withdrawn: u64,
    /// The forge-wide count below which a stranger (no `read` right, not known) may still
    /// withdraw an untracked record.
    pub pre_withdrawn_for_strangers: u64,
}

impl Default for IdentityLimits {
    fn default() -> Self {
        Self {
            pre_withdrawn_per_did: tartan_identity_api::MAX_PRE_WITHDRAWN_PER_DID,
            pre_withdrawn: tartan_identity_api::MAX_PRE_WITHDRAWN,
            pre_withdrawn_for_strangers: tartan_identity_api::MAX_PRE_WITHDRAWN_FOR_STRANGERS,
        }
    }
}

impl Services {
    /// A repository's clone URL: `<TARTAN_PUBLIC_URL>/<path>.git`, which the gateway forwards to
    /// the repository's location on the Git host.
    pub fn clone_url(&self, path: &crate::NodePath) -> String {
        format!("{}/{path}.git", self.public_url.trim_end_matches('/'))
    }

    /// Whether an account with these canonical references is one of the forge's owners.
    pub fn is_owner<S: AsRef<str>>(&self, references: &[S]) -> bool {
        tartan_config::deployment::matches_any(&self.owners, references)
    }

    /// Whether an account with these canonical references may read: an owner, or one the
    /// `readers` or `participants` setting admits.
    pub fn can_read<S: AsRef<str>>(&self, references: &[S]) -> bool {
        self.is_owner(references)
            || self.readers.admits(references)
            || self.participants.admits(references)
    }

    /// The DIDs listed in `owners`, which the identity actor watches.
    pub fn owner_dids(&self) -> Vec<String> {
        self.owners
            .iter()
            .filter_map(|owner| match owner {
                IdentityRef::Did(did) => Some(did.as_str().to_owned()),
                _ => None,
            })
            .collect()
    }

    /// The process's proof-reuse cache exposed via the [`ProofCache`] trait.
    pub fn proof_cache(&self) -> Arc<dyn ProofCache> {
        installed_proof_cache()
    }

    /// Narrow view of the Git host for repository lifecycle operations.
    pub fn git_admin(&self) -> &dyn GitRepoAdmin {
        &self.git_host
    }

    /// Narrow view of the Git host for tree/file reads.
    pub fn git_tree(&self) -> &dyn GitTreeReader {
        &self.git_host
    }

    /// Narrow view of the Git host for object-graph walks.
    pub fn git_objects(&self) -> &dyn GitObjectReader {
        &self.git_host
    }

    /// Narrow view of the Git host for browsing, search, and Jujutsu reads.
    pub fn git_browser(&self) -> &dyn GitBrowser {
        &self.git_host
    }

    /// The commit (or tag object) the branch or tag `ref_name` of `owner/name` points at on the
    /// Git host now, or `None` when there is none.
    pub(crate) async fn resolve_ref(
        &self,
        owner: &str,
        name: &str,
        ref_name: &str,
    ) -> Result<Option<String>> {
        let (kind, short) = if let Some(short) = ref_name.strip_prefix("refs/heads/") {
            ("branch", short)
        } else if let Some(short) = ref_name.strip_prefix("refs/tags/") {
            ("tag", short)
        } else {
            anyhow::bail!("{ref_name:?} is not a branch or a tag");
        };
        let reply = self
            .git_browser()
            .browse(owner, name, &format!("resolve/{short}"), None, None)
            .await?;
        match reply.status {
            404 => return Ok(None),
            200 => {}
            status => anyhow::bail!("the Git host answered {status}"),
        }
        let found: serde_json::Value = serde_json::from_slice(&reply.body)?;
        // The host takes the longest ref that the path starts with, and a branch before a tag.
        if found["kind"] != kind || found["ref"] != short || found["path"] != "" {
            return Ok(None);
        }
        Ok(found["sha"].as_str().map(str::to_owned))
    }
}

// Actors are built by the Rivet runtime, which gives them no constructor arguments, so the
// services they need are installed once per process before the registry serves.
static SERVICES: OnceLock<Services> = OnceLock::new();

/// Installs the services for every actor in this process. Call once, before serving.
pub fn install_services(services: Services) -> Result<()> {
    SERVICES
        .set(services)
        .map_err(|_| anyhow!("services are already installed"))
}

/// The URL of the Git host location `owner/name` itself, which the gateway's Git proxy forwards
/// to: `<TARTAN_GIT_HOST_URL>/<owner>/<name>.git`.
pub fn git_host_url(owner: &str, name: &str) -> Result<String> {
    Ok(services()?.git_admin().clone_url(owner, name))
}

/// A read-only Git alternate, always derived from the target's internal Git location.
pub fn git_host_local_objects(owner: &str, name: &str) -> Option<PathBuf> {
    services().ok()?.git_admin().local_objects(owner, name)
}

/// The forge's own Git host credential (see [`GitHost::forwarding_token`]).
pub fn git_host_forwarding_token() -> Result<Option<String>> {
    Ok(services()?.git_admin().forwarding_token())
}

/// Reads the Git host's browsing API for the location `owner/name` (see [`GitHost::browse`]).
pub async fn git_host_browse(
    owner: &str,
    name: &str,
    rest: &str,
    query: Option<&str>,
    if_none_match: Option<&str>,
) -> Result<BrowseReply> {
    services()?
        .git_browser()
        .browse(owner, name, rest, query, if_none_match)
        .await
}

/// What Jujutsu recorded in `commits` in the Git host location `owner/name` (see
/// [`GitHost::jj_commits`]).
pub async fn git_host_jj_commits(
    owner: &str,
    name: &str,
    commits: &[String],
) -> Result<HashMap<String, JjCommit>> {
    services()?
        .git_browser()
        .jj_commits(owner, name, commits)
        .await
}

/// The unresolved conflict of `commit` in the Git host location `owner/name` (see
/// [`GitHost::conflicts`]).
pub async fn git_host_conflicts(owner: &str, name: &str, commit: &str) -> Result<Conflicts> {
    services()?
        .git_browser()
        .conflicts(owner, name, commit)
        .await
}

/// The installed services.
pub(crate) fn services() -> Result<&'static Services> {
    SERVICES
        .get()
        .ok_or_else(|| anyhow!("install_services was not called before serving actors"))
}
