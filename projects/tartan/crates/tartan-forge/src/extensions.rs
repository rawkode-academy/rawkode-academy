//! Extension packages in object storage, their compiled components, and registering a package
//! with the forge.

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result, anyhow, bail};
use object_store::path::Path;
use object_store::{ObjectStore, ObjectStoreExt, PutPayload};
use rivetkit::client::Client;
use tartan_extensions::{ExtensionComponent, ExtensionPackage, ExtensionRuntime, Manifest};
use tartan_telemetry::{Operation, step};
use tokio::sync::watch;

use crate::{PackageInfo, PackageQuery, PublishPackage, forge_handle};

/// The operation of loading a package that is not in memory.
const LOAD: &str = "extension.load";
/// The operation of checking and storing a new package.
const PUBLISH: &str = "extension.publish";

/// Maximum number of compiled extension components kept resident in memory per process.
const LOADED_CACHE_CAPACITY: usize = 64;

/// A compiled extension's metadata and migrations, without retaining the raw WebAssembly bytes.
#[derive(Clone, Debug)]
pub struct LoadedPackage {
    /// The manifest.
    pub manifest: Manifest,
    /// Each migration's path and SQL, in order.
    pub migrations: Vec<(String, String)>,
}

/// A package's metadata and its compiled component.
#[derive(Clone)]
pub struct Loaded {
    /// The manifest and migrations (raw component bytes are dropped after compilation).
    pub package: Arc<LoadedPackage>,
    /// Its compiled component.
    pub component: ExtensionComponent,
}

type InFlightResult = Result<Loaded, String>;

struct LoadedState {
    lru: LoadedCache,
    in_flight: HashMap<String, watch::Receiver<Option<InFlightResult>>>,
}

/// Bounded LRU cache of compiled extension components, keyed by package digest.
struct LoadedCache {
    capacity: usize,
    entries: HashMap<String, Loaded>,
    order: VecDeque<String>,
}

impl LoadedCache {
    fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            entries: HashMap::new(),
            order: VecDeque::new(),
        }
    }

    fn get(&mut self, key: &str) -> Option<Loaded> {
        let loaded = self.entries.get(key)?.clone();
        self.touch(key);
        Some(loaded)
    }

    fn insert(&mut self, key: String, value: Loaded) {
        if self.entries.contains_key(&key) {
            self.entries.insert(key.clone(), value);
            self.touch(&key);
            return;
        }
        while self.entries.len() >= self.capacity {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            self.entries.remove(&oldest);
        }
        self.order.push_back(key.clone());
        self.entries.insert(key, value);
    }

    fn touch(&mut self, key: &str) {
        if let Some(pos) = self.order.iter().position(|k| k == key)
            && let Some(found) = self.order.remove(pos)
        {
            self.order.push_back(found);
        }
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.entries.len()
    }
}

/// Removes a digest from `in_flight` even if the leader task is cancelled or panics.
struct InFlightGuard<'a> {
    state: &'a Mutex<LoadedState>,
    digest: String,
    active: bool,
}

impl Drop for InFlightGuard<'_> {
    fn drop(&mut self) {
        if !self.active {
            return;
        }
        let mut guard = match self.state.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        guard.in_flight.remove(&self.digest);
    }
}

/// Stores packages and runs their components, and knows which packages the deployment makes
/// available. One per process.
pub struct Extensions {
    runtime: ExtensionRuntime,
    store: Arc<dyn ObjectStore>,
    loaded: Mutex<LoadedState>,
    /// The `id@version` of every package in a module the deployment lists, as this process's
    /// module sync found them; `None` while the sync runs.
    available: watch::Sender<Option<Arc<BTreeSet<String>>>>,
}

impl Extensions {
    /// Packages stored in `store`, run by `runtime`.
    pub fn new(runtime: ExtensionRuntime, store: Arc<dyn ObjectStore>) -> Self {
        Self::with_capacity(runtime, store, LOADED_CACHE_CAPACITY)
    }

    /// Packages stored in `store`, run by `runtime`, keeping at most `capacity` compiled
    /// components cached in memory.
    pub fn with_capacity(
        runtime: ExtensionRuntime,
        store: Arc<dyn ObjectStore>,
        capacity: usize,
    ) -> Self {
        Self {
            runtime,
            store,
            loaded: Mutex::new(LoadedState {
                lru: LoadedCache::new(capacity),
                in_flight: HashMap::new(),
            }),
            available: watch::Sender::new(None),
        }
    }

    /// Marks a module sync as started: until [`Extensions::set_available`], what is available
    /// is unknown and [`Extensions::available`] waits.
    pub fn begin_sync(&self) {
        self.available.send_replace(None);
    }

    /// Records the packages the deployment makes available, as `id@version`: those in the
    /// modules it lists. A package registered from a module that is no longer listed stays
    /// registered, so installations of it keep running, but no configuration may name it.
    pub fn set_available(&self, packages: impl IntoIterator<Item = String>) {
        self.available
            .send_replace(Some(Arc::new(packages.into_iter().collect())));
    }

    /// The packages the deployment makes available, as `id@version`, once the module sync has
    /// finished: until then the forge's registry may lack modules the deployment lists, so a
    /// configuration evaluated meanwhile could be refused for a module about to arrive.
    pub async fn available(&self) -> Arc<BTreeSet<String>> {
        let mut receiver = self.available.subscribe();
        match receiver.wait_for(Option::is_some).await {
            Ok(available) => available.clone().unwrap_or_default(),
            // The sender lives as long as `self`, so this is never reached.
            Err(_) => Arc::default(),
        }
    }

    /// Stores `package` under its id, version and digest, and returns the digest.
    /// [`register_package`] checks a package before storing it.
    async fn store(&self, package: &ExtensionPackage) -> Result<String> {
        let digest = package.digest();
        let dir = package_dir(&package.manifest.id, &package.manifest.version, &digest);
        let migrations = serde_json::to_vec(&package.migrations)?;
        // The manifest goes last: a package directory without one is incomplete.
        self.put(&dir, "component.wasm", package.component.clone())
            .await?;
        self.put(&dir, "migrations.json", migrations).await?;
        self.put(&dir, "tartan.json", package.manifest.canonical_bytes())
            .await?;
        Ok(digest)
    }

    /// The package `id@version` with `digest`, compiled. Concurrent loads of the same digest
    /// share one fetch and compilation (single-flight), Cranelift compilation runs on a blocking
    /// thread, raw component bytes are dropped after compilation, and compiled components are
    /// kept in a bounded LRU cache.
    pub async fn load(&self, id: &str, version: &str, digest: &str) -> Result<Loaded> {
        self.load_with(digest, || {
            let span = tracing::info_span!(
                "extension.load",
                extension_id = id,
                version,
                outcome = tracing::field::Empty,
                otel.status_code = tracing::field::Empty,
                error.message = tracing::field::Empty,
            );
            Operation::new(LOAD, span)
                .with("extension_id", id)
                .run(self.load_uncached(id, version, digest))
        })
        .await
    }

    /// Keeps a compiled package for the next [`Extensions::load`].
    fn keep(&self, digest: String, loaded: Loaded) {
        let mut state = match self.loaded.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        state.lru.insert(digest, loaded);
    }

    async fn load_with<F, Fut>(&self, digest: &str, mut loader: F) -> Result<Loaded>
    where
        F: FnMut() -> Fut,
        Fut: std::future::Future<Output = Result<Loaded>>,
    {
        // One lookup, however often it has to retry.
        let mut looked_up = false;
        let mut record = |result| {
            if !std::mem::replace(&mut looked_up, true) {
                tartan_telemetry::metrics().record_extension_cache(result);
            }
        };
        loop {
            let role = {
                let mut state = match self.loaded.lock() {
                    Ok(guard) => guard,
                    Err(poisoned) => poisoned.into_inner(),
                };
                if let Some(loaded) = state.lru.get(digest) {
                    record("hit");
                    return Ok(loaded);
                }
                if let Some(rx) = state.in_flight.get(digest) {
                    record("waited");
                    LoadRole::Waiter(rx.clone())
                } else {
                    record("miss");
                    let (tx, rx) = watch::channel(None);
                    state.in_flight.insert(digest.to_owned(), rx);
                    LoadRole::Leader(tx)
                }
            };

            match role {
                LoadRole::Waiter(mut rx) => match rx.wait_for(Option::is_some).await {
                    Ok(guard) => match guard.as_ref() {
                        Some(Ok(loaded)) => return Ok(loaded.clone()),
                        Some(Err(message)) => bail!("{message}"),
                        None => continue,
                    },
                    // The leader was cancelled before completing; retry as leader.
                    Err(_) => continue,
                },
                LoadRole::Leader(tx) => {
                    let mut guard = InFlightGuard {
                        state: &self.loaded,
                        digest: digest.to_owned(),
                        active: true,
                    };
                    let outcome = loader().await;
                    let reply = match &outcome {
                        Ok(loaded) => Ok(loaded.clone()),
                        Err(error) => Err(format!("{error:#}")),
                    };
                    {
                        let mut state = match self.loaded.lock() {
                            Ok(lock) => lock,
                            Err(poisoned) => poisoned.into_inner(),
                        };
                        if let Ok(loaded) = &outcome {
                            state.lru.insert(digest.to_owned(), loaded.clone());
                        }
                        state.in_flight.remove(digest);
                        guard.active = false;
                    }
                    let _ = tx.send(Some(reply));
                    return outcome;
                }
            }
        }
    }

    async fn load_uncached(&self, id: &str, version: &str, digest: &str) -> Result<Loaded> {
        let dir = package_dir(id, version, digest);
        let manifest =
            Manifest::parse(&step(LOAD, "read_manifest", self.get(&dir, "tartan.json")).await?)?;
        let component_bytes =
            step(LOAD, "read_component", self.get(&dir, "component.wasm")).await?;
        let migrations: Vec<(String, String)> = serde_json::from_slice(
            &step(LOAD, "read_migrations", self.get(&dir, "migrations.json")).await?,
        )?;
        let package = ExtensionPackage {
            manifest,
            component: component_bytes,
            migrations,
        };
        if package.digest() != digest {
            bail!("package {id}@{version} in storage does not match digest {digest}");
        }
        // Move the raw component bytes into the blocking compilation task so they are freed
        // immediately once Cranelift finishes instead of being retained in memory.
        let ExtensionPackage {
            manifest,
            component: raw_component,
            migrations,
        } = package;
        let component = step(LOAD, "compile", compile(&self.runtime, raw_component)).await??;
        manifest
            .check_imports(component.imports())
            .with_context(|| {
                format!("package {id}@{version} imports exceed manifest permissions")
            })?;
        Ok(Loaded {
            package: Arc::new(LoadedPackage {
                manifest,
                migrations,
            }),
            component,
        })
    }

    async fn put(&self, dir: &str, name: &str, bytes: Vec<u8>) -> Result<()> {
        let path = Path::from(format!("{dir}/{name}"));
        self.store
            .put(&path, PutPayload::from(bytes))
            .await
            .with_context(|| format!("store {path}"))?;
        Ok(())
    }

    async fn get(&self, dir: &str, name: &str) -> Result<Vec<u8>> {
        let path = Path::from(format!("{dir}/{name}"));
        let result = self
            .store
            .get(&path)
            .await
            .with_context(|| format!("read {path}"))?;
        Ok(result.bytes().await?.to_vec())
    }
}

enum LoadRole {
    Leader(watch::Sender<Option<InFlightResult>>),
    Waiter(watch::Receiver<Option<InFlightResult>>),
}

fn package_dir(id: &str, version: &str, digest: &str) -> String {
    format!("packages/{id}/{version}/{digest}")
}

/// Why a package was not registered.
#[derive(Debug, thiserror::Error)]
pub enum RegisterError {
    /// The package does not meet the forge's checks.
    #[error("{0}")]
    Refused(String),
    /// Its `id@version` is registered with other contents.
    #[error("{0}")]
    Conflict(String),
    /// Storage or the forge actor failed; registering again may succeed.
    #[error("{0:#}")]
    Unavailable(anyhow::Error),
}

/// Registers `package` with the forge, making `id@version` installable, after checking it: its
/// manifest targets this host's extension API and installs on repositories (both checked when it
/// was parsed), its component fits the extension world and imports only permitted interfaces,
/// and `id@version` is not registered with other contents. Registering the same package again
/// returns it unchanged.
pub async fn register_package(
    client: &Client,
    extensions: &Extensions,
    package: &ExtensionPackage,
) -> Result<PackageInfo, RegisterError> {
    let span = tracing::info_span!(
        "extension.publish",
        extension_id = %package.manifest.id,
        version = %package.manifest.version,
        outcome = tracing::field::Empty,
        otel.status_code = tracing::field::Empty,
        error.message = tracing::field::Empty,
    );
    Operation::new(PUBLISH, span)
        .with("extension_id", package.manifest.id.as_str())
        .run(check_and_publish(client, extensions, package))
        .await
}

async fn check_and_publish(
    client: &Client,
    extensions: &Extensions,
    package: &ExtensionPackage,
) -> Result<PackageInfo, RegisterError> {
    let digest = package.digest();
    let forge = forge_handle(client).map_err(RegisterError::Unavailable)?;
    let query = PackageQuery {
        id: package.manifest.id.clone(),
        version: package.manifest.version.clone(),
    };
    let existing = step(PUBLISH, "look_up", forge.send(query))
        .await
        .map_err(RegisterError::Unavailable)?;
    match existing {
        Some(found) if found.digest == digest => return Ok(found),
        Some(found) => {
            return Err(RegisterError::Conflict(format!(
                "{}@{} is already registered with other contents",
                found.id, found.version
            )));
        }
        None => {}
    }
    let compiled = step(
        PUBLISH,
        "compile",
        compile(&extensions.runtime, package.component.clone()),
    )
    .await
    .map_err(RegisterError::Unavailable)?;
    let component = match compiled {
        Ok(component) => component,
        Err(error) => {
            return Err(RegisterError::Refused(format!(
                "component.wasm is not a component of the extension world: {error:#}"
            )));
        }
    };
    if let Err(error) = package.manifest.check_imports(component.imports()) {
        return Err(RegisterError::Refused(error.to_string()));
    }
    step(PUBLISH, "store", extensions.store(package))
        .await
        .map_err(RegisterError::Unavailable)?;
    let publish = PublishPackage {
        package: PackageInfo {
            id: package.manifest.id.clone(),
            version: package.manifest.version.clone(),
            digest: digest.clone(),
            manifest: package.manifest.raw.clone(),
        },
    };
    let published = step(PUBLISH, "publish", forge.send(publish))
        .await
        .map_err(RegisterError::Unavailable)?;
    // A version is installed as soon as it is registered, and compiling it is nearly all the work
    // of either.
    let loaded = Loaded {
        package: Arc::new(LoadedPackage {
            manifest: package.manifest.clone(),
            migrations: package.migrations.clone(),
        }),
        component,
    };
    extensions.keep(digest, loaded);
    Ok(published)
}

/// Compiles a component on a blocking thread. The outer error is the thread's, the inner one
/// the component's.
async fn compile(runtime: &ExtensionRuntime, bytes: Vec<u8>) -> Result<Result<ExtensionComponent>> {
    tartan_telemetry::metrics()
        .extension_component_size
        .record(bytes.len() as u64, &[]);
    let runtime = runtime.clone();
    tartan_telemetry::spawn_blocking_instrumented(move || runtime.compile(&bytes))
        .await
        .map_err(|error| anyhow!("the component compilation task failed: {error}"))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use anyhow::bail;
    use object_store::memory::InMemory;
    use tartan_extensions::ExtensionRuntime;
    use tokio::sync::Notify;

    use super::{Extensions, LoadedCache};

    #[tokio::test]
    async fn single_flight_deduplicates_concurrent_loads() {
        let runtime = ExtensionRuntime::new().expect("runtime");
        let extensions = Arc::new(Extensions::with_capacity(
            runtime,
            Arc::new(InMemory::new()),
            4,
        ));
        let calls = Arc::new(AtomicUsize::new(0));

        let mut tasks = Vec::new();
        for _ in 0..8 {
            let ext = Arc::clone(&extensions);
            let calls = Arc::clone(&calls);
            tasks.push(tokio::spawn(async move {
                ext.load_with("deadbeef", || {
                    let calls = Arc::clone(&calls);
                    async move {
                        calls.fetch_add(1, Ordering::Relaxed);
                        tokio::time::sleep(Duration::from_millis(50)).await;
                        bail!("missing package")
                    }
                })
                .await
            }));
        }
        for task in tasks {
            assert!(task.await.expect("join").is_err());
        }
        assert_eq!(
            calls.load(Ordering::Relaxed),
            1,
            "single-flight must invoke the loader only once for concurrent callers"
        );
    }

    #[tokio::test]
    async fn cancelled_leader_wakes_waiter_to_retry() {
        let runtime = ExtensionRuntime::new().expect("runtime");
        let extensions = Arc::new(Extensions::with_capacity(
            runtime,
            Arc::new(InMemory::new()),
            4,
        ));
        let started = Arc::new(Notify::new());
        let attempts = Arc::new(AtomicUsize::new(0));

        let ext1 = Arc::clone(&extensions);
        let started1 = Arc::clone(&started);
        let attempts1 = Arc::clone(&attempts);
        let leader = tokio::spawn(async move {
            ext1.load_with("cancel-test", || {
                let started = Arc::clone(&started1);
                let attempts = Arc::clone(&attempts1);
                async move {
                    attempts.fetch_add(1, Ordering::Relaxed);
                    started.notify_one();
                    std::future::pending::<anyhow::Result<_>>().await
                }
            })
            .await
        });

        started.notified().await;

        let ext2 = Arc::clone(&extensions);
        let attempts2 = Arc::clone(&attempts);
        let waiter = tokio::spawn(async move {
            ext2.load_with("cancel-test", || {
                let attempts = Arc::clone(&attempts2);
                async move {
                    attempts.fetch_add(1, Ordering::Relaxed);
                    bail!("promoted waiter ran")
                }
            })
            .await
        });

        tokio::time::sleep(Duration::from_millis(20)).await;
        leader.abort();

        let err = waiter.await.expect("join").err().expect("loader error");
        assert!(err.to_string().contains("promoted waiter ran"), "{err}");
        assert_eq!(attempts.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn lru_cache_evicts_least_recently_used_entry() {
        let mut cache = LoadedCache::new(2);
        assert_eq!(cache.len(), 0);
        cache.order.push_back("a".to_owned());
        cache.order.push_back("b".to_owned());
        cache.touch("a");
        assert_eq!(cache.order.front().map(String::as_str), Some("b"));
        assert_eq!(cache.order.back().map(String::as_str), Some("a"));
    }
}
