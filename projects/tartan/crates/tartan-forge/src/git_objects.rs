//! Reading the objects a ref update introduced (design D8, *Reading objects*).
//!
//! [`GitCache`] fetches from the Git host over smart HTTP with gix into a bare cache repository
//! per Git host repository, under `TARTAN_STATE_DIR/git`, and walks it there. The cache is a
//! disposable optimisation: it is pruned by least-recently-used repository above a size bound
//! and rebuilt on demand. The Git host token reaches gix as an in-memory `http.extraHeader` for
//! each fetch; it is never written to the cache repository's configuration.
//!
//! Every object read is hashed again from its bytes with collision-detecting SHA-1 (gix 0.90's
//! `sha1` feature, gix-hash's `sha1dc` backend), and an object whose bytes do not hash to its id,
//! or whose hashing detects a collision attempt, is refused.

use std::collections::{HashMap, HashSet, VecDeque};
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use gix::bstr::{BStr, BString};
use serde::{Deserialize, Serialize};

/// The most commits one update lists for judging.
pub const WALK_LIMIT: usize = 1000;

/// The kind of a judged object.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ObjectKind {
    /// A commit.
    Commit,
    /// An annotated tag.
    Tag,
}

impl ObjectKind {
    /// The kind as stored.
    pub fn as_str(self) -> &'static str {
        match self {
            ObjectKind::Commit => "commit",
            ObjectKind::Tag => "tag",
        }
    }

    /// Parses a stored kind.
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "commit" => Some(ObjectKind::Commit),
            "tag" => Some(ObjectKind::Tag),
            _ => None,
        }
    }
}

/// A listed object's content, without the `<kind> <size>\0` header.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RawObject {
    /// The object id (hex).
    pub oid: String,
    /// Its kind.
    pub kind: ObjectKind,
    /// Its content.
    pub bytes: Vec<u8>,
}

/// What a ref update introduced.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Walk {
    /// The objects to judge, newest first: the annotated tags `new` names (outermost first),
    /// the commit they peel to (the tip), then every commit in `old..new` up to the limit.
    pub listed: Vec<(String, ObjectKind)>,
    /// The content of each listed object that `skip` did not exclude.
    pub raw: Vec<RawObject>,
    /// Whether the walk stopped at the limit.
    pub truncated: bool,
    /// When `new` names a tag whose peeled target is not a commit (a tree or blob): that
    /// object's id. Such a tip is never compliant on a covered ref.
    pub tip_not_commit: Option<String>,
}

/// The update's `new` is no longer served by the Git host (force-pushed away before the check
/// ran). It is not transient: the check gives up at once.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("object {oid} is no longer on the host")]
pub struct ObjectNotServed {
    /// The object.
    pub oid: String,
}

/// Bare cache repositories under one directory.
#[derive(Debug)]
pub struct GitCache {
    root: PathBuf,
    max_bytes: u64,
    // Serializes and throttles full-tree LRU pruning so reads never stampede disk walks.
    prune_state: Mutex<Option<Instant>>,
}

/// The default bound on the cache's size before least-recently-used repositories are removed.
pub const GIT_CACHE_MAX_BYTES: u64 = 2 * 1024 * 1024 * 1024;

/// Minimum interval between full-tree cache prunes when `max_bytes` is at production scale.
const PRUNE_MIN_INTERVAL: Duration = Duration::from_secs(30);
/// Small-cache threshold below which pruning runs eagerly on every fetch (e.g. unit tests).
const PRUNE_EAGER_MAX_BYTES: u64 = 1024 * 1024;
/// Maximum wall-clock duration for a single `gix` fetch before cancellation.
const FETCH_TIMEOUT: Duration = Duration::from_secs(60);
/// Maximum commits inspected by `is_ancestor` before bailing out.
const MAX_ANCESTOR_WALK: usize = 50_000;
/// Maximum tree entries visited in a single tree traversal (`files`, `search`, `conflicts`).
pub(crate) const MAX_TREE_ENTRIES: usize = 100_000;

fn lock_table() -> &'static Mutex<HashMap<PathBuf, Arc<Mutex<()>>>> {
    static LOCKS: OnceLock<Mutex<HashMap<PathBuf, Arc<Mutex<()>>>>> = OnceLock::new();
    LOCKS.get_or_init(Default::default)
}

/// One lock per cache repository, so two fetches into one repository never interleave.
fn repository_lock(path: &Path) -> Arc<Mutex<()>> {
    let mut locks = lock_table().lock().unwrap_or_else(|e| e.into_inner());
    locks.entry(path.to_owned()).or_default().clone()
}

/// Removes `path` from the global lock map when no other caller holds a reference to its lock.
fn remove_repository_lock(path: &Path, held: &Arc<Mutex<()>>) {
    let mut locks = lock_table().lock().unwrap_or_else(|e| e.into_inner());
    if locks
        .get(path)
        .is_some_and(|entry| Arc::ptr_eq(entry, held) && Arc::strong_count(entry) <= 2)
    {
        locks.remove(path);
    }
}

fn parse_oid(hex: &str) -> Result<gix::ObjectId> {
    gix::ObjectId::from_hex(hex.as_bytes())
        .map_err(|error| anyhow!("{hex:?} is not an object id: {error}"))
}

/// A gix error with its sources, so the remote's own message (such as `not our ref`) is kept.
fn chain(error: impl std::error::Error) -> anyhow::Error {
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        text.push_str(": ");
        text.push_str(&cause.to_string());
        source = cause.source();
    }
    anyhow!(text)
}

/// Whether a fetch error says the host does not serve the object.
fn not_served(error: &str) -> bool {
    error.contains("not our ref")
        || error.contains("unadvertised object")
        || error.contains("no such remote ref")
        || error.contains("not found")
}

fn finish_op<T>(
    op: &'static str,
    started: Instant,
    span: &tracing::Span,
    result: Result<T>,
) -> Result<T> {
    let outcome = if result.is_ok() { "ok" } else { "error" };
    span.record("outcome", outcome);
    if result.is_err() {
        span.record("otel.status_code", "ERROR");
    }
    tartan_telemetry::metrics().record_git_cache_op(op, outcome, started.elapsed());
    result
}

impl GitCache {
    /// A cache under `root`, bounded at `max_bytes`.
    pub fn new(root: impl Into<PathBuf>, max_bytes: u64) -> Self {
        Self {
            root: root.into(),
            max_bytes,
            prune_state: Mutex::new(None),
        }
    }

    /// The cache repository for `key` (such as `owner/name`). Appends `.git` without replacing
    /// any existing extension in the repository name (so `acme/foo.bar` and `acme/foo.baz` never
    /// collide at `acme/foo.git`).
    fn path(&self, key: &str) -> Result<PathBuf> {
        let mut path = self.root.clone();
        for part in key.split('/') {
            if part.is_empty() || part == "." || part == ".." || part.contains('\\') {
                bail!("{key:?} is not a repository key");
            }
            path.push(part);
        }
        let mut os = path.into_os_string();
        os.push(".git");
        Ok(PathBuf::from(os))
    }

    /// Deletes the cached bare repository for `key` and removes its lock entry.
    pub fn remove_repo(&self, key: &str) {
        let started = Instant::now();
        let span = tracing::info_span!(
            "git_cache.remove_repo",
            key,
            outcome = tracing::field::Empty
        );
        let _entered = span.enter();
        let Ok(path) = self.path(key) else {
            span.record("outcome", "invalid");
            tartan_telemetry::metrics().record_git_cache_op(
                "remove_repo",
                "invalid",
                started.elapsed(),
            );
            return;
        };
        let lock = repository_lock(&path);
        let _held = lock.lock().unwrap_or_else(|e| e.into_inner());
        let outcome = if std::fs::remove_dir_all(&path).is_ok() {
            "ok"
        } else {
            "missing"
        };
        remove_repository_lock(&path, &lock);
        span.record("outcome", outcome);
        tartan_telemetry::metrics().record_git_cache_op("remove_repo", outcome, started.elapsed());
    }

    /// Local objects for a disposable import to borrow read-only. A cache miss or
    /// eviction must never authorize a push or affect the durable Git repository.
    pub(crate) fn object_dir(&self, key: &str) -> Option<PathBuf> {
        self.path(key).ok().map(|path| path.join("objects"))
    }

    fn open(&self, path: &Path) -> Result<gix::Repository> {
        let repo = if path.join("HEAD").exists() {
            gix::open(path).with_context(|| format!("open {}", path.display()))?
        } else {
            std::fs::create_dir_all(path)?;
            gix::init_bare(path).with_context(|| format!("init {}", path.display()))?
        };
        // Mark the repository as used, for least-recently-used pruning.
        let _ = std::fs::write(path.join("tartan-used"), b"");
        Ok(repo)
    }

    /// Fetches `oids` from `url` unless every one of them is present already. Returns `true` if
    /// a remote fetch was performed, `false` on a pure cache hit.
    fn ensure(
        &self,
        repo: &mut gix::Repository,
        url: &str,
        token: Option<&str>,
        oids: &[gix::ObjectId],
    ) -> Result<bool> {
        let started = Instant::now();
        let missing: Vec<gix::ObjectId> = oids
            .iter()
            .filter(|oid| !repo.has_object(**oid))
            .copied()
            .collect();
        if missing.is_empty() {
            tartan_telemetry::metrics().record_git_cache_op("fetch", "hit", started.elapsed());
            return Ok(false);
        }
        let span = tracing::info_span!(
            "git_cache.fetch",
            missing = missing.len(),
            outcome = tracing::field::Empty,
            otel.status_code = tracing::field::Empty,
        );
        let _entered = span.enter();
        if let Some(token) = token {
            // In memory only: the snapshot is committed to this handle, never to disk.
            let mut config = repo.config_snapshot_mut();
            config
                .set_raw_value(
                    "http.extraHeader",
                    format!("Authorization: Bearer {token}").as_str(),
                )
                .map_err(|error| anyhow!("set the Git host credential: {error}"))?;
            config
                .commit()
                .map_err(|error| anyhow!("apply the Git host credential: {error}"))?;
        }
        let refspecs: Vec<String> = missing
            .iter()
            .map(|oid| format!("{oid}:refs/tartan/fetched/{oid}"))
            .collect();
        let cancel = Arc::new(AtomicBool::new(false));
        let done = Arc::new((Mutex::new(false), Condvar::new()));
        let watchdog_cancel = Arc::clone(&cancel);
        let watchdog_done = Arc::clone(&done);
        let watchdog = std::thread::Builder::new()
            .name("tartan-gix-timeout".to_owned())
            .spawn(move || {
                let (lock, cvar) = &*watchdog_done;
                let guard = lock.lock().unwrap_or_else(|e| e.into_inner());
                let (guard, _) = cvar
                    .wait_timeout_while(guard, FETCH_TIMEOUT, |finished| !*finished)
                    .unwrap_or_else(|e| e.into_inner());
                if !*guard {
                    watchdog_cancel.store(true, Ordering::Relaxed);
                }
            })
            .ok();

        let fetched = (|| -> Result<()> {
            let remote = repo
                .remote_at(url)
                .map_err(chain)?
                .with_fetch_tags(gix::remote::fetch::Tags::None)
                .with_refspecs(
                    refspecs.iter().map(String::as_str),
                    gix::remote::Direction::Fetch,
                )
                .map_err(chain)?;
            let connection = remote
                .connect(gix::remote::Direction::Fetch)
                .map_err(chain)?;
            connection
                .prepare_fetch(gix::progress::Discard, Default::default())
                .map_err(chain)?
                .receive(gix::progress::Discard, &cancel)
                .map_err(chain)?;
            Ok(())
        })();

        {
            let (lock, cvar) = &*done;
            *lock.lock().unwrap_or_else(|e| e.into_inner()) = true;
            cvar.notify_all();
        }
        if let Some(handle) = watchdog {
            let _ = handle.join();
        }

        if let Err(error) = fetched {
            if cancel.load(Ordering::Relaxed) {
                span.record("outcome", "timeout");
                span.record("otel.status_code", "ERROR");
                tartan_telemetry::metrics().record_git_cache_op(
                    "fetch",
                    "timeout",
                    started.elapsed(),
                );
                bail!(
                    "fetch from {} timed out after {}s",
                    redact(url),
                    FETCH_TIMEOUT.as_secs()
                );
            }
            let text = format!("{error:#}");
            if not_served(&text)
                && let Some(oid) = missing.first()
            {
                span.record("outcome", "not_served");
                tartan_telemetry::metrics().record_git_cache_op(
                    "fetch",
                    "not_served",
                    started.elapsed(),
                );
                return Err(anyhow::Error::new(ObjectNotServed {
                    oid: oid.to_string(),
                })
                .context(text));
            }
            span.record("outcome", "error");
            span.record("otel.status_code", "ERROR");
            tartan_telemetry::metrics().record_git_cache_op("fetch", "error", started.elapsed());
            return Err(error.context(format!("fetch from {}", redact(url))));
        }
        for oid in &missing {
            if !repo.has_object(*oid) {
                span.record("outcome", "not_served");
                tartan_telemetry::metrics().record_git_cache_op(
                    "fetch",
                    "not_served",
                    started.elapsed(),
                );
                return Err(ObjectNotServed {
                    oid: oid.to_string(),
                }
                .into());
            }
        }
        span.record("outcome", "ok");
        tartan_telemetry::metrics().record_git_cache_op("fetch", "ok", started.elapsed());
        Ok(true)
    }

    /// Lists what the update `hidden..new` of the repository at `url` introduced (design D8,
    /// *Two sets per update*), leaving [`Walk::raw`] empty: [`Self::read_objects`] or
    /// [`Self::read_objects_or_fetch`] reads the listed objects wanted. Blocking: call it from a
    /// blocking task.
    pub fn list_new_objects(
        &self,
        key: &str,
        url: &str,
        token: Option<&str>,
        new: &str,
        hidden: &[String],
        limit: usize,
    ) -> Result<Walk> {
        let started = Instant::now();
        let span = tracing::info_span!(
            "git_cache.list_new_objects",
            key,
            outcome = tracing::field::Empty,
            otel.status_code = tracing::field::Empty,
        );
        let _entered = span.enter();
        let result = (|| -> Result<Walk> {
            let path = self.path(key)?;
            let lock = repository_lock(&path);
            let (walk, fetched) = {
                let _held = lock.lock().unwrap_or_else(|e| e.into_inner());
                let mut repo = self.open(&path)?;
                let new_id = parse_oid(new)?;
                let mut fetched = self.ensure(&mut repo, url, token, &[new_id])?;
                // The hidden tips are fetched when they can be; one the host no longer serves hides
                // nothing, so the walk only lists more.
                let mut hide = Vec::new();
                for old in hidden {
                    let old_id = parse_oid(old)?;
                    if old_id.is_null() {
                        continue;
                    }
                    match self.ensure(&mut repo, url, token, &[old_id]) {
                        Ok(did_fetch) => {
                            fetched |= did_fetch;
                            hide.push(old_id);
                        }
                        Err(error) if error.downcast_ref::<ObjectNotServed>().is_some() => {}
                        Err(error) => return Err(error),
                    }
                }
                (list(&repo, new_id, &hide, limit)?, fetched)
            };
            if fetched {
                self.maybe_prune(&path);
            }
            Ok(walk)
        })();
        finish_op("list_new_objects", started, &span, result)
    }

    /// Those of `oids` that the cache repository for `key` holds, without fetching. Blocking:
    /// call it from a blocking task.
    pub fn held(&self, key: &str, oids: &[String]) -> Result<Vec<String>> {
        let path = self.path(key)?;
        let lock = repository_lock(&path);
        let _held = lock.lock().unwrap_or_else(|e| e.into_inner());
        let repo = self.open(&path)?;
        let mut held = Vec::new();
        for oid in oids {
            if repo.has_object(parse_oid(oid)?) {
                held.push(oid.clone());
            }
        }
        Ok(held)
    }

    /// Reads `oids` (each a listed commit or tag) from the cache repository for `key`, checking
    /// each against its id. Blocking: call it from a blocking task.
    pub fn read_objects(&self, key: &str, oids: &[String]) -> Result<Vec<RawObject>> {
        let started = Instant::now();
        let span = tracing::info_span!(
            "git_cache.read_objects",
            key,
            count = oids.len(),
            outcome = tracing::field::Empty,
            otel.status_code = tracing::field::Empty,
        );
        let _entered = span.enter();
        let result = (|| -> Result<Vec<RawObject>> {
            let path = self.path(key)?;
            let lock = repository_lock(&path);
            let _held = lock.lock().unwrap_or_else(|e| e.into_inner());
            let repo = gix::open(&path).with_context(|| format!("open {}", path.display()))?;
            read_raw_objects(&repo, oids)
        })();
        finish_op("read_objects", started, &span, result)
    }

    /// Reads `oids` from the cache repository for `key`, transparently re-fetching from `url` if
    /// the cache entry was evicted between [`Self::list_new_objects`] and reading.
    pub fn read_objects_or_fetch(
        &self,
        key: &str,
        url: &str,
        token: Option<&str>,
        oids: &[String],
    ) -> Result<Vec<RawObject>> {
        let started = Instant::now();
        let span = tracing::info_span!(
            "git_cache.read_objects_or_fetch",
            key,
            count = oids.len(),
            outcome = tracing::field::Empty,
            otel.status_code = tracing::field::Empty,
        );
        let _entered = span.enter();
        let result = (|| -> Result<Vec<RawObject>> {
            let path = self.path(key)?;
            let lock = repository_lock(&path);
            let (objects, fetched) = {
                let _held = lock.lock().unwrap_or_else(|e| e.into_inner());
                let mut repo = self.open(&path)?;
                let parsed = oids
                    .iter()
                    .map(|oid| parse_oid(oid))
                    .collect::<Result<Vec<_>>>()?;
                let fetched = self.ensure(&mut repo, url, token, &parsed)?;
                (read_raw_objects(&repo, oids)?, fetched)
            };
            if fetched {
                self.maybe_prune(&path);
            }
            Ok(objects)
        })();
        finish_op("read_objects_or_fetch", started, &span, result)
    }

    /// Whether `ancestor` is `head` or one of its ancestors in the repository at `url`.
    /// Blocking: call it from a blocking task.
    pub fn is_ancestor(
        &self,
        key: &str,
        url: &str,
        token: Option<&str>,
        ancestor: &str,
        head: &str,
    ) -> Result<bool> {
        let started = Instant::now();
        let span = tracing::info_span!(
            "git_cache.is_ancestor",
            key,
            outcome = tracing::field::Empty,
            otel.status_code = tracing::field::Empty,
        );
        let _entered = span.enter();
        let result = (|| -> Result<bool> {
            let path = self.path(key)?;
            let lock = repository_lock(&path);
            let (result, fetched) = {
                let _held = lock.lock().unwrap_or_else(|e| e.into_inner());
                let mut repo = self.open(&path)?;
                let (ancestor, head) = (parse_oid(ancestor)?, parse_oid(head)?);
                let fetched = self.ensure(&mut repo, url, token, &[head])?;
                if ancestor == head {
                    (true, fetched)
                } else {
                    (walk_contains(&repo, head, ancestor)?, fetched)
                }
            };
            if fetched {
                self.maybe_prune(&path);
            }
            Ok(result)
        })();
        finish_op("is_ancestor", started, &span, result)
    }

    /// Searches the files of `commit` in the repository at `url`: paths containing `query`,
    /// and lines containing it in text files, within `limits`. A query with no capital letter
    /// matches case-insensitively. An empty query lists the paths only. Blocking: call it from
    /// a blocking task.
    pub fn search(
        &self,
        key: &str,
        url: &str,
        token: Option<&str>,
        commit: &str,
        query: &str,
        limits: &SearchLimits,
    ) -> Result<SearchResult> {
        let started = Instant::now();
        let span = tracing::info_span!(
            "git_cache.search",
            key,
            outcome = tracing::field::Empty,
            otel.status_code = tracing::field::Empty,
        );
        let _entered = span.enter();
        let result = (|| -> Result<SearchResult> {
            let path = self.path(key)?;
            let lock = repository_lock(&path);
            let (result, fetched) = {
                let _held = lock.lock().unwrap_or_else(|e| e.into_inner());
                let mut repo = self.open(&path)?;
                let id = parse_oid(commit)?;
                let fetched = self.ensure(&mut repo, url, token, &[id])?;
                (search_commit(&repo, id, query, limits)?, fetched)
            };
            if fetched {
                self.maybe_prune(&path);
            }
            Ok(result)
        })();
        finish_op("search", started, &span, result)
    }

    /// The files of `commit` in the repository at `url` whose paths `wanted` picks, with their
    /// contents as text, failing past `max_files` files or `max_bytes` bytes, or on a picked
    /// file that is not UTF-8. Blocking: call it from a blocking task.
    #[allow(clippy::too_many_arguments)]
    pub fn files(
        &self,
        key: &str,
        url: &str,
        token: Option<&str>,
        commit: &str,
        wanted: for<'p> fn(&'p str) -> bool,
        max_files: usize,
        max_bytes: usize,
    ) -> Result<std::collections::BTreeMap<String, String>> {
        let started = Instant::now();
        let span = tracing::info_span!(
            "git_cache.files",
            key,
            outcome = tracing::field::Empty,
            otel.status_code = tracing::field::Empty,
        );
        let _entered = span.enter();
        let result = (|| -> Result<std::collections::BTreeMap<String, String>> {
            let path = self.path(key)?;
            let lock = repository_lock(&path);
            let (result, fetched) = {
                let _held = lock.lock().unwrap_or_else(|e| e.into_inner());
                let mut repo = self.open(&path)?;
                let id = parse_oid(commit)?;
                let fetched = self.ensure(&mut repo, url, token, &[id])?;
                let tree = repo.find_commit(id).map_err(chain)?.tree().map_err(chain)?;
                let (entries, truncated) = walk_tree_entries(&repo, &tree, MAX_TREE_ENTRIES, true)?;
                if truncated {
                    bail!("repository tree exceeds {MAX_TREE_ENTRIES} entries");
                }
                let mut found = std::collections::BTreeMap::new();
                let mut bytes = 0_u64;
                for (file, _mode, oid) in entries {
                    if !wanted(&file) {
                        continue;
                    }
                    let header = repo.find_header(oid).map_err(chain)?;
                    bytes = bytes.saturating_add(header.size());
                    if found.len() >= max_files || bytes > max_bytes as u64 {
                        bail!("more than {max_files} files or {max_bytes} bytes");
                    }
                    let blob = repo.find_object(oid).map_err(chain)?;
                    let text = String::from_utf8(blob.data.clone())
                        .map_err(|_| anyhow!("{file} is not UTF-8"))?;
                    found.insert(file, text);
                }
                (found, fetched)
            };
            if fetched {
                self.maybe_prune(&path);
            }
            Ok(result)
        })();
        finish_op("files", started, &span, result)
    }

    /// What Jujutsu recorded in each of `commits` in the repository at `url` (its change id,
    /// and whether it holds a conflict), keyed by commit id. Commits Jujutsu did not write are
    /// left out. Blocking: call it from a blocking task.
    pub fn jj_commits(
        &self,
        key: &str,
        url: &str,
        token: Option<&str>,
        commits: &[String],
    ) -> Result<HashMap<String, JjCommit>> {
        let started = Instant::now();
        let span = tracing::info_span!(
            "git_cache.jj_commits",
            key,
            count = commits.len(),
            outcome = tracing::field::Empty,
            otel.status_code = tracing::field::Empty,
        );
        let _entered = span.enter();
        let result = (|| -> Result<HashMap<String, JjCommit>> {
            let path = self.path(key)?;
            let lock = repository_lock(&path);
            let (found, fetched) = {
                let _held = lock.lock().unwrap_or_else(|e| e.into_inner());
                let mut repo = self.open(&path)?;
                let ids = commits
                    .iter()
                    .map(|oid| parse_oid(oid))
                    .collect::<Result<Vec<_>>>()?;
                let fetched = self.ensure(&mut repo, url, token, &ids)?;
                let mut found = HashMap::new();
                for id in ids {
                    let (kind, bytes) = read_checked(&repo, id)?;
                    if kind != gix::object::Kind::Commit {
                        continue;
                    }
                    let info = jj::jj_commit(&bytes);
                    if info != JjCommit::default() {
                        found.insert(id.to_string(), info);
                    }
                }
                (found, fetched)
            };
            if fetched {
                self.maybe_prune(&path);
            }
            Ok(found)
        })();
        finish_op("jj_commits", started, &span, result)
    }

    /// The unresolved conflict Jujutsu recorded in `commit` of the repository at `url`, path
    /// by path; no paths for a commit without one. Blocking: call it from a blocking task.
    pub fn conflicts(
        &self,
        key: &str,
        url: &str,
        token: Option<&str>,
        commit: &str,
    ) -> Result<Conflicts> {
        let started = Instant::now();
        let span = tracing::info_span!(
            "git_cache.conflicts",
            key,
            outcome = tracing::field::Empty,
            otel.status_code = tracing::field::Empty,
        );
        let _entered = span.enter();
        let result = (|| -> Result<Conflicts> {
            let path = self.path(key)?;
            let lock = repository_lock(&path);
            let (result, fetched) = {
                let _held = lock.lock().unwrap_or_else(|e| e.into_inner());
                let mut repo = self.open(&path)?;
                let id = parse_oid(commit)?;
                let fetched = self.ensure(&mut repo, url, token, &[id])?;
                (jj::conflicts_of(&repo, id)?, fetched)
            };
            if fetched {
                self.maybe_prune(&path);
            }
            Ok(result)
        })();
        finish_op("conflicts", started, &span, result)
    }

    /// Serialized, throttled LRU prune: runs at most once per [`PRUNE_MIN_INTERVAL`] (or eagerly
    /// when `max_bytes <= PRUNE_EAGER_MAX_BYTES`) and skips immediately if another prune is
    /// already running.
    pub(crate) fn maybe_prune(&self, keep: &Path) {
        let Ok(mut last_prune) = self.prune_state.try_lock() else {
            return;
        };
        let now = Instant::now();
        if self.max_bytes > PRUNE_EAGER_MAX_BYTES
            && let Some(prev) = *last_prune
            && now.duration_since(prev) < PRUNE_MIN_INTERVAL
        {
            return;
        }
        *last_prune = Some(now);
        self.prune_unlocked(keep);
    }

    /// Removes least-recently-used cache repositories, other than `keep`, while the cache is
    /// larger than its bound.
    fn prune_unlocked(&self, keep: &Path) {
        let started = Instant::now();
        let span = tracing::info_span!(
            "git_cache.prune",
            removed = tracing::field::Empty,
            bytes_freed = tracing::field::Empty,
            outcome = tracing::field::Empty,
        );
        let _entered = span.enter();
        let mut repos = Vec::new();
        collect_repositories(&self.root, &mut repos);
        let mut sized: Vec<(PathBuf, u64, std::time::SystemTime)> = repos
            .into_iter()
            .map(|path| {
                let used = std::fs::metadata(path.join("tartan-used"))
                    .and_then(|m| m.modified())
                    .unwrap_or(std::time::UNIX_EPOCH);
                let size = dir_size(&path);
                (path, size, used)
            })
            .collect();
        let mut total: u64 = sized.iter().map(|(_, size, _)| size).sum();
        if total <= self.max_bytes {
            span.record("removed", 0_u64);
            span.record("bytes_freed", 0_u64);
            span.record("outcome", "ok");
            tartan_telemetry::metrics().record_git_cache_op("prune", "ok", started.elapsed());
            return;
        }
        sized.sort_by_key(|(_, _, used)| *used);
        let mut removed = 0_u64;
        let mut bytes_freed = 0_u64;
        for (path, size, _) in sized {
            if total <= self.max_bytes {
                break;
            }
            if path == keep {
                continue;
            }
            let lock = repository_lock(&path);
            let Ok(_held) = lock.try_lock() else {
                // Skip repositories actively in use by another task.
                continue;
            };
            if Arc::strong_count(&lock) > 2 {
                continue;
            }
            if std::fs::remove_dir_all(&path).is_ok() {
                total = total.saturating_sub(size);
                removed = removed.saturating_add(1);
                bytes_freed = bytes_freed.saturating_add(size);
                drop(_held);
                remove_repository_lock(&path, &lock);
            }
        }
        let outcome = if removed > 0 { "evicted" } else { "ok" };
        span.record("removed", removed);
        span.record("bytes_freed", bytes_freed);
        span.record("outcome", outcome);
        tartan_telemetry::metrics().record_git_cache_op("prune", outcome, started.elapsed());
    }
}

fn read_raw_objects(repo: &gix::Repository, oids: &[String]) -> Result<Vec<RawObject>> {
    oids.iter()
        .map(|oid| {
            let (kind, bytes) = read_checked(repo, parse_oid(oid)?)?;
            let kind = match kind {
                gix::object::Kind::Commit => ObjectKind::Commit,
                gix::object::Kind::Tag => ObjectKind::Tag,
                other => bail!("object {oid} is a {other}, not a commit or tag"),
            };
            Ok(RawObject {
                oid: oid.clone(),
                kind,
                bytes,
            })
        })
        .collect()
}

/// One tree entry collected by [`walk_tree_entries`]: `(path, mode, oid)`.
pub(crate) type TreeWalkEntry = (String, gix::objs::tree::EntryMode, gix::ObjectId);

/// Walks a Git tree breadth-first with a strict cap of `max_entries` entries, avoiding unbounded
/// in-memory materialization on huge trees. Returns `(entries, truncated)`.
pub(crate) fn walk_tree_entries(
    repo: &gix::Repository,
    tree: &gix::Tree<'_>,
    max_entries: usize,
    blobs_only: bool,
) -> Result<(Vec<TreeWalkEntry>, bool)> {
    struct CappedVisitor {
        path_deque: VecDeque<BString>,
        path: BString,
        visited: usize,
        max_entries: usize,
        blobs_only: bool,
        truncated: bool,
        entries: Vec<TreeWalkEntry>,
    }

    impl gix::traverse::tree::Visit for CappedVisitor {
        fn pop_back_tracked_path_and_set_current(&mut self) {
            self.path = self.path_deque.pop_back().unwrap_or_default();
        }

        fn pop_front_tracked_path_and_set_current(&mut self) {
            self.path = self.path_deque.pop_front().unwrap_or_default();
        }

        // The traversal pops a component after this, as after `push_path_component`, so the
        // component is pushed onto the current path too, as gix's own `Recorder` does.
        fn push_back_tracked_path_component(&mut self, component: &BStr) {
            self.push_path_component(component);
            self.path_deque.push_back(self.path.clone());
        }

        fn push_path_component(&mut self, component: &BStr) {
            if !self.path.is_empty() && !component.is_empty() {
                self.path.push(b'/');
            }
            self.path.extend_from_slice(component);
        }

        fn pop_path_component(&mut self) {
            if let Some(pos) = self.path.iter().rposition(|&b| b == b'/') {
                self.path.truncate(pos);
            } else {
                self.path.clear();
            }
        }

        fn visit_tree(
            &mut self,
            _entry: &gix::objs::tree::EntryRef<'_>,
        ) -> gix::traverse::tree::visit::Action {
            self.visited += 1;
            if self.visited > self.max_entries {
                self.truncated = true;
                return ControlFlow::Break(());
            }
            ControlFlow::Continue(true)
        }

        fn visit_nontree(
            &mut self,
            entry: &gix::objs::tree::EntryRef<'_>,
        ) -> gix::traverse::tree::visit::Action {
            self.visited += 1;
            if self.visited > self.max_entries {
                self.truncated = true;
                return ControlFlow::Break(());
            }
            if !self.blobs_only || entry.mode.is_blob() {
                self.entries
                    .push((self.path.to_string(), entry.mode, entry.oid.to_owned()));
            }
            ControlFlow::Continue(true)
        }
    }

    let mut visitor = CappedVisitor {
        path_deque: VecDeque::new(),
        path: BString::default(),
        visited: 0,
        max_entries,
        blobs_only,
        truncated: false,
        entries: Vec::new(),
    };
    let mut state = gix::traverse::tree::breadthfirst::State::default();
    let res = gix::traverse::tree::breadthfirst(
        gix::objs::TreeRefIter::from_bytes(&tree.data, tree.id.kind()),
        &mut state,
        &repo.objects,
        &mut visitor,
    );
    if visitor.truncated {
        return Ok((visitor.entries, true));
    }
    res.map_err(chain)?;
    Ok((visitor.entries, false))
}

/// The URL without credentials, for error messages.
fn redact(url: &str) -> String {
    match reqwest::Url::parse(url) {
        Ok(mut parsed) => {
            let _ = parsed.set_username("");
            let _ = parsed.set_password(None);
            parsed.to_string()
        }
        Err(_) => url.to_owned(),
    }
}

fn collect_repositories(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        if path.extension().is_some_and(|e| e == "git") && path.join("HEAD").exists() {
            out.push(path);
        } else {
            collect_repositories(&path, out);
        }
    }
}

fn dir_size(dir: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .map(|entry| match entry.metadata() {
            Ok(meta) if meta.is_dir() => dir_size(&entry.path()),
            Ok(meta) => meta.len(),
            Err(_) => 0,
        })
        .sum()
}

/// Reads `id`'s kind and content, checking that the content hashes to `id` with
/// collision-detecting SHA-1.
fn read_checked(repo: &gix::Repository, id: gix::ObjectId) -> Result<(gix::object::Kind, Vec<u8>)> {
    let object = repo
        .find_object(id)
        .map_err(|error| anyhow!("read {id}: {error}"))?;
    let kind = object.kind;
    let data = object.data.clone();
    let computed = gix::objs::compute_hash(id.kind(), kind, &data)
        .map_err(|error| anyhow!("object {id} failed collision-detecting hashing: {error}"))?;
    if computed != id {
        bail!("object {id} does not hash to its id");
    }
    Ok((kind, data))
}

/// The `change-id` header of a raw commit, as Jujutsu writes it: its change id in Jujutsu's
/// reverse-hex alphabet (`k`..`z`). Only the headers, before the first blank line, are read.
pub fn change_id_header(commit: &[u8]) -> Option<String> {
    for line in commit.split(|b| *b == b'\n') {
        if line.is_empty() {
            return None;
        }
        if let Some(value) = line.strip_prefix(b"change-id ") {
            let value = std::str::from_utf8(value).ok()?.trim();
            let valid = !value.is_empty() && value.bytes().all(|b| (b'k'..=b'z').contains(&b));
            return valid.then(|| value.to_owned());
        }
    }
    None
}

/// The target of a raw annotated tag.
fn tag_target(data: &[u8]) -> Result<gix::ObjectId> {
    let tag = gix::objs::TagRef::from_bytes(data, gix::hash::Kind::Sha1)
        .map_err(|error| anyhow!("{error}"))?;
    Ok(tag.target())
}

/// The commit `id` names, peeling annotated tags; `None` when it is not a commit underneath.
fn peel_to_commit(repo: &gix::Repository, id: gix::ObjectId) -> Result<Option<gix::ObjectId>> {
    let mut current = id;
    for _ in 0..=64 {
        let (kind, data) = read_checked(repo, current)?;
        match kind {
            gix::object::Kind::Commit => return Ok(Some(current)),
            gix::object::Kind::Tag => current = tag_target(&data)?,
            _ => return Ok(None),
        }
    }
    bail!("tag {id} nests more than 64 tags")
}

fn list(
    repo: &gix::Repository,
    new: gix::ObjectId,
    hidden: &[gix::ObjectId],
    limit: usize,
) -> Result<Walk> {
    let mut walk = Walk::default();
    // Peel `new` through nested tags; each tag on the way is judged.
    let mut current = new;
    let tip = loop {
        let (kind, data) = read_checked(repo, current)?;
        match kind {
            gix::object::Kind::Tag => {
                walk.listed.push((current.to_string(), ObjectKind::Tag));
                current = tag_target(&data)?;
                if walk.listed.len() > 64 {
                    bail!("tag {new} nests more than 64 tags");
                }
            }
            gix::object::Kind::Commit => break Some(current),
            _ => {
                walk.tip_not_commit = Some(current.to_string());
                break None;
            }
        }
    };
    if let Some(tip) = tip {
        walk.listed.push((tip.to_string(), ObjectKind::Commit));
        let mut seen: HashSet<gix::ObjectId> = HashSet::from([tip]);
        // The rev-walk hides only commits, so each hidden tip is peeled through its tags, as
        // git does for `^old`; one that is not a commit underneath hides nothing.
        let mut peeled = Vec::with_capacity(hidden.len());
        for id in hidden {
            if let Some(commit) = peel_to_commit(repo, *id)? {
                peeled.push(commit);
            }
        }
        let commits = repo
            .rev_walk([tip])
            .with_hidden(peeled)
            .sorting(gix::revision::walk::Sorting::ByCommitTime(
                gix::traverse::commit::simple::CommitTimeOrder::NewestFirst,
            ))
            .all()
            .map_err(|error| anyhow!("walk from {tip}: {error}"))?;
        let mut counted = 1usize;
        for info in commits {
            let info = info.map_err(|error| anyhow!("walk from {tip}: {error}"))?;
            if !seen.insert(info.id) {
                continue;
            }
            if counted >= limit {
                walk.truncated = true;
                break;
            }
            counted += 1;
            walk.listed.push((info.id.to_string(), ObjectKind::Commit));
        }
    }
    Ok(walk)
}

/// Whether `target` is reachable from `head`, bounded by [`MAX_ANCESTOR_WALK`] commits.
fn walk_contains(
    repo: &gix::Repository,
    head: gix::ObjectId,
    target: gix::ObjectId,
) -> Result<bool> {
    let commits = repo
        .rev_walk([head])
        .all()
        .map_err(|error| anyhow!("walk from {head}: {error}"))?;
    for (seen, info) in commits.enumerate() {
        if seen >= MAX_ANCESTOR_WALK {
            bail!("ancestor walk from {head} exceeded {MAX_ANCESTOR_WALK} commits");
        }
        let info = info.map_err(|error| anyhow!("walk from {head}: {error}"))?;
        if info.id == target {
            return Ok(true);
        }
    }
    Ok(false)
}

/// An in-memory object graph that answers [`Walk`]s the same way [`GitCache`] does, for fakes
/// of the Git host in tests. Commits and tags are stored with their raw content; the walk reads
/// parents from the content.
#[derive(Debug, Default)]
pub struct MemoryObjects {
    objects: Mutex<HashMap<String, (String, Vec<u8>)>>,
}

impl MemoryObjects {
    /// Stores an object (`kind` is `commit`, `tag`, `tree` or `blob`) and returns its SHA-1 id.
    pub fn insert(&self, kind: &str, bytes: Vec<u8>) -> String {
        let object_kind = match kind {
            "commit" => gix::object::Kind::Commit,
            "tag" => gix::object::Kind::Tag,
            "tree" => gix::object::Kind::Tree,
            _ => gix::object::Kind::Blob,
        };
        let oid = gix::objs::compute_hash(gix::hash::Kind::Sha1, object_kind, &bytes)
            .map(|id| id.to_string())
            .unwrap_or_default();
        self.objects
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(oid.clone(), (kind.to_owned(), bytes));
        oid
    }

    /// Forgets an object, as a host does once nothing references it.
    pub fn remove(&self, oid: &str) {
        self.objects
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(oid);
    }

    /// Whether the object is stored.
    pub fn contains(&self, oid: &str) -> bool {
        self.objects
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains_key(oid)
    }

    fn get(&self, oid: &str) -> Option<(String, Vec<u8>)> {
        self.objects
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(oid)
            .cloned()
    }

    fn parents(&self, oid: &str) -> Vec<String> {
        let Some((kind, bytes)) = self.get(oid) else {
            return Vec::new();
        };
        if kind != "commit" {
            return Vec::new();
        }
        gix::objs::CommitRef::from_bytes(&bytes, gix::hash::Kind::Sha1)
            .map(|commit| commit.parents().map(|p| p.to_string()).collect())
            .unwrap_or_default()
    }

    fn committed_at(&self, oid: &str) -> i64 {
        self.get(oid)
            .and_then(|(_, bytes)| {
                gix::objs::CommitRef::from_bytes(&bytes, gix::hash::Kind::Sha1)
                    .ok()
                    .and_then(|c| c.committer().ok().map(|s| s.seconds()))
            })
            .unwrap_or_default()
    }

    /// Lists the objects introduced by `hidden..new` and fills [`Walk::raw`] for the
    /// objects for which `skip` returns `false`. The disk cache splits these steps
    /// between [`GitCache::list_new_objects`] and [`GitCache::read_objects`].
    pub fn read_new_objects(
        &self,
        new: &str,
        hidden: &[String],
        limit: usize,
        skip: &(dyn Fn(&str) -> bool + Send + Sync),
    ) -> Result<Walk> {
        let mut walk = Walk::default();
        let mut current = new.to_owned();
        let tip = loop {
            let Some((kind, bytes)) = self.get(&current) else {
                return Err(ObjectNotServed { oid: current }.into());
            };
            match kind.as_str() {
                "tag" => {
                    walk.listed.push((current.clone(), ObjectKind::Tag));
                    current = tag_target(&bytes)?.to_string();
                }
                "commit" => break Some(current),
                _ => {
                    walk.tip_not_commit = Some(current);
                    break None;
                }
            }
        };
        if let Some(tip) = tip {
            let mut hidden_set = HashSet::new();
            // Hidden tips are peeled through tags, as the cache's walk does.
            let mut stack: Vec<String> = Vec::new();
            for hidden_tip in hidden {
                let mut current = hidden_tip.clone();
                while let Some((kind, bytes)) = self.get(&current) {
                    match kind.as_str() {
                        "tag" => current = tag_target(&bytes)?.to_string(),
                        "commit" => {
                            stack.push(current);
                            break;
                        }
                        _ => break,
                    }
                }
            }
            while let Some(oid) = stack.pop() {
                if hidden_set.insert(oid.clone()) {
                    stack.extend(self.parents(&oid));
                }
            }
            walk.listed.push((tip.clone(), ObjectKind::Commit));
            let mut seen = HashSet::from([tip.clone()]);
            let mut queue: Vec<String> = self.parents(&tip);
            let mut found = Vec::new();
            while let Some(oid) = queue.pop() {
                if hidden_set.contains(&oid) || !seen.insert(oid.clone()) || !self.contains(&oid) {
                    continue;
                }
                queue.extend(self.parents(&oid));
                found.push(oid);
            }
            found.sort_by_key(|oid| std::cmp::Reverse(self.committed_at(oid)));
            for oid in found {
                if walk.listed.len()
                    - walk
                        .listed
                        .iter()
                        .filter(|(_, k)| *k == ObjectKind::Tag)
                        .count()
                    >= limit
                {
                    walk.truncated = true;
                    break;
                }
                walk.listed.push((oid, ObjectKind::Commit));
            }
        }
        for (oid, kind) in &walk.listed {
            if skip(oid) {
                continue;
            }
            if let Some((_, bytes)) = self.get(oid) {
                walk.raw.push(RawObject {
                    oid: oid.clone(),
                    kind: *kind,
                    bytes,
                });
            }
        }
        Ok(walk)
    }

    /// Whether `ancestor` is `head` or one of its ancestors.
    pub fn is_ancestor(&self, ancestor: &str, head: &str) -> Result<bool> {
        if !self.contains(head) {
            return Err(ObjectNotServed {
                oid: head.to_owned(),
            }
            .into());
        }
        let mut seen = HashSet::new();
        let mut stack = vec![head.to_owned()];
        while let Some(oid) = stack.pop() {
            if oid == ancestor {
                return Ok(true);
            }
            if seen.len() >= MAX_ANCESTOR_WALK {
                bail!("ancestor walk from {head} exceeded {MAX_ANCESTOR_WALK} commits");
            }
            if seen.insert(oid.clone()) {
                stack.extend(self.parents(&oid));
            }
        }
        Ok(false)
    }
}

mod commits;
mod impact;
mod jj;
pub use commits::{CommitPage, CommitRange, ListedCommit};
pub use impact::ChangedPaths;
pub use jj::{ConflictPath, ConflictTerm, Conflicts, JjCommit};

#[cfg(test)]
mod tests;

/// How much one search may read and answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchLimits {
    /// The most paths answered.
    pub paths: usize,
    /// The most matching lines answered.
    pub matches: usize,
    /// Files larger than this are not searched.
    pub file_bytes: u64,
    /// The most bytes read in all.
    pub total_bytes: u64,
}

impl Default for SearchLimits {
    fn default() -> Self {
        Self {
            paths: 20_000,
            matches: 200,
            file_bytes: 1 << 20,
            total_bytes: 64 << 20,
        }
    }
}

/// One matching line.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchMatch {
    /// The file.
    pub path: String,
    /// The line number, from 1.
    pub line: usize,
    /// The first 300 characters of the matching line.
    pub text: String,
}

/// What a search found.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchResult {
    /// The commit searched.
    pub sha: String,
    /// Paths containing the query (every file path, for an empty query), sorted.
    pub paths: Vec<String>,
    /// Matching lines, by path then line.
    pub matches: Vec<SearchMatch>,
    /// How many files the commit has.
    pub files: usize,
    /// Whether a limit cut the answer short.
    pub truncated: bool,
}

/// Matching lines are cut at this many characters.
pub const LINE_CHARS: usize = 300;

fn search_commit(
    repo: &gix::Repository,
    id: gix::ObjectId,
    query: &str,
    limits: &SearchLimits,
) -> Result<SearchResult> {
    let tree = repo.find_commit(id).map_err(chain)?.tree().map_err(chain)?;
    let (raw_entries, tree_truncated) = walk_tree_entries(repo, &tree, MAX_TREE_ENTRIES, true)?;
    let mut entries: Vec<(String, gix::ObjectId)> = raw_entries
        .into_iter()
        .map(|(path, _mode, oid)| (path, oid))
        .collect();
    entries.sort();
    let mut result = SearchResult {
        sha: id.to_string(),
        files: entries.len(),
        truncated: tree_truncated,
        ..SearchResult::default()
    };
    let fold = !query.chars().any(char::is_uppercase);
    let needle = if fold {
        query.to_lowercase()
    } else {
        query.to_owned()
    };
    let contains = |text: &str| {
        if fold {
            text.to_lowercase().contains(&needle)
        } else {
            text.contains(&needle)
        }
    };
    for (path, _) in &entries {
        if needle.is_empty() || contains(path) {
            if result.paths.len() == limits.paths {
                result.truncated = true;
                break;
            }
            result.paths.push(path.clone());
        }
    }
    if needle.is_empty() {
        return Ok(result);
    }
    let mut read = 0_u64;
    'files: for (path, oid) in &entries {
        let header = repo.find_header(*oid).map_err(chain)?;
        if header.size() > limits.file_bytes {
            continue;
        }
        if read + header.size() > limits.total_bytes {
            result.truncated = true;
            break;
        }
        read += header.size();
        let blob = repo.find_object(*oid).map_err(chain)?;
        let data = &blob.data;
        if data[..data.len().min(8000)].contains(&0) {
            continue;
        }
        let text = String::from_utf8_lossy(data);
        for (index, line) in text.lines().enumerate() {
            if contains(line) {
                if result.matches.len() == limits.matches {
                    result.truncated = true;
                    break 'files;
                }
                result.matches.push(SearchMatch {
                    path: path.clone(),
                    line: index + 1,
                    text: line.chars().take(LINE_CHARS).collect(),
                });
            }
        }
    }
    Ok(result)
}
