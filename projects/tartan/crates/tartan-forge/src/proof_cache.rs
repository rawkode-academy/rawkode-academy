//! The proof-reuse cache (design D8 step 5): a `getRecord` answer fetched for a record is
//! reused for at most ten minutes by later checks of the same record in this process.
//!
//! It lives in memory in each process, so dropping an entry is best effort: correctness never
//! rests on a drop but on confirming every revocation with a fresh fetch (design D7,
//! *Confirming before revoking*) and on `SignerStanding`. Entries are dropped for a DID when an
//! identity or account event arrives for it or a refresh finds its `#atproto` key or PDS
//! changed, and for a record when a Jetstream `delete` or `update` arrives for it. A re-proof
//! (`ReproveSignature`) never reads it.

use std::collections::HashMap;
use std::fmt::Debug;
use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use anyhow::Result;
use tokio::sync::Notify;
use tracing::Instrument as _;

/// How long a cached proof may be reused.
pub const REUSE_MS: i64 = 10 * 60 * 1000;
/// The most entries kept; beyond it, expired entries are dropped, then the oldest.
pub const MAX_ENTRIES: usize = 10_000;
/// Default memory cap across all cached proof entries (64 MiB).
pub const MAX_BYTES: usize = 64 * 1024 * 1024;

/// A `getRecord` answer and the evidence it was proved against.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CachedProof {
    /// The PDS it came from.
    pub pds: String,
    /// The `#atproto` key (a `did:key`) it was proved against.
    pub atproto_key: String,
    /// The CAR as fetched.
    pub car: Arc<Vec<u8>>,
    /// When it was fetched (clock milliseconds).
    pub fetched_at_ms: i64,
}

impl CachedProof {
    fn approx_bytes(&self, did: &str, rkey: &str) -> usize {
        did.len()
            .saturating_add(rkey.len())
            .saturating_add(self.pds.len())
            .saturating_add(self.atproto_key.len())
            .saturating_add(self.car.len())
    }
}

/// Abstract proof-reuse cache exposed via [`crate::Services::proof_cache`].
pub trait ProofCache: Send + Sync + Debug {
    /// The proof of `(did, rkey)` fetched less than [`REUSE_MS`] before `now_ms`, if any.
    fn get(&self, did: &str, rkey: &str, now_ms: i64) -> Option<CachedProof>;

    /// Keeps `proof` for `(did, rkey)`, enforcing entry and byte bounds.
    fn put(&self, did: &str, rkey: &str, proof: CachedProof);

    /// Drops every cached proof of `did`.
    fn drop_did(&self, did: &str);

    /// Drops the cached proof of `(did, rkey)`.
    fn drop_record(&self, did: &str, rkey: &str);

    /// How many entries are cached.
    fn len(&self) -> usize;

    /// Whether nothing is cached.
    fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Approximate total bytes currently held in the cache.
    fn total_bytes(&self) -> usize;
}

#[derive(Debug)]
struct CacheState {
    entries: HashMap<(String, String), (CachedProof, usize)>,
    total_bytes: usize,
}

/// In-memory proof cache with entry count cap, byte cap, and single-flight request coalescing.
#[derive(Debug)]
pub struct MemoryProofCache {
    max_entries: usize,
    max_bytes: usize,
    state: Mutex<CacheState>,
    inflight: Mutex<HashMap<(String, String), Arc<Notify>>>,
}

impl Default for MemoryProofCache {
    fn default() -> Self {
        Self::with_limits(MAX_ENTRIES, MAX_BYTES)
    }
}

impl MemoryProofCache {
    /// Creates a cache bounded by `max_entries` and `max_bytes`.
    pub fn with_limits(max_entries: usize, max_bytes: usize) -> Self {
        Self {
            max_entries,
            max_bytes,
            state: Mutex::new(CacheState {
                entries: HashMap::new(),
                total_bytes: 0,
            }),
            inflight: Mutex::new(HashMap::new()),
        }
    }

    fn lock(&self) -> MutexGuard<'_, CacheState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn get_raw(&self, did: &str, rkey: &str, now_ms: i64) -> Option<CachedProof> {
        let state = self.lock();
        state
            .entries
            .get(&(did.to_owned(), rkey.to_owned()))
            .filter(|(proof, _)| now_ms - proof.fetched_at_ms < REUSE_MS)
            .map(|(proof, _)| proof.clone())
    }

    /// The proof of `(did, rkey)` fetched less than [`REUSE_MS`] before `now_ms`, if any.
    pub fn get(&self, did: &str, rkey: &str, now_ms: i64) -> Option<CachedProof> {
        let span =
            tracing::info_span!("proof_cache.get", did, rkey, result = tracing::field::Empty,);
        let _entered = span.enter();
        let found = self.get_raw(did, rkey, now_ms);
        let result = if found.is_some() { "hit" } else { "miss" };
        span.record("result", result);
        tartan_telemetry::metrics().record_proof_cache(result);
        found
    }

    /// Keeps `proof` for `(did, rkey)`, evicting expired and oldest entries to stay within both
    /// `max_entries` and `max_bytes`.
    pub fn put(&self, did: &str, rkey: &str, proof: CachedProof) {
        let span = tracing::info_span!(
            "proof_cache.put",
            did,
            rkey,
            evicted = tracing::field::Empty,
        );
        let _entered = span.enter();
        let entry_bytes = proof.approx_bytes(did, rkey);
        if self.max_entries == 0 || entry_bytes > self.max_bytes {
            span.record("evicted", 0_u64);
            return;
        }
        let mut evicted = 0_u64;
        {
            let mut state = self.lock();
            let CacheState {
                entries,
                total_bytes,
            } = &mut *state;
            let key = (did.to_owned(), rkey.to_owned());
            if let Some((_, old_bytes)) = entries.remove(&key) {
                *total_bytes = total_bytes.saturating_sub(old_bytes);
            }
            let now = proof.fetched_at_ms;
            if entries.len() >= self.max_entries
                || total_bytes.saturating_add(entry_bytes) > self.max_bytes
            {
                entries.retain(|_, (kept, bytes)| {
                    let fresh = now - kept.fetched_at_ms < REUSE_MS;
                    if !fresh {
                        *total_bytes = total_bytes.saturating_sub(*bytes);
                        evicted = evicted.saturating_add(1);
                    }
                    fresh
                });
                while entries.len() >= self.max_entries
                    || total_bytes.saturating_add(entry_bytes) > self.max_bytes
                {
                    let Some(oldest) = entries
                        .iter()
                        .min_by_key(|(_, (kept, _))| kept.fetched_at_ms)
                        .map(|(k, _)| k.clone())
                    else {
                        break;
                    };
                    if let Some((_, removed_bytes)) = entries.remove(&oldest) {
                        *total_bytes = total_bytes.saturating_sub(removed_bytes);
                        evicted = evicted.saturating_add(1);
                    }
                }
            }
            *total_bytes = total_bytes.saturating_add(entry_bytes);
            entries.insert(key, (proof, entry_bytes));
        }
        span.record("evicted", evicted);
        if evicted > 0 {
            tartan_telemetry::metrics().record_proof_cache_count("evict", evicted);
        }
    }

    /// Drops every cached proof of `did`.
    pub fn drop_did(&self, did: &str) {
        let span =
            tracing::info_span!("proof_cache.drop_did", did, evicted = tracing::field::Empty,);
        let _entered = span.enter();
        let mut evicted = 0_u64;
        {
            let mut state = self.lock();
            let CacheState {
                entries,
                total_bytes,
            } = &mut *state;
            entries.retain(|(cached, _), (_, bytes)| {
                if cached == did {
                    *total_bytes = total_bytes.saturating_sub(*bytes);
                    evicted = evicted.saturating_add(1);
                    false
                } else {
                    true
                }
            });
        }
        span.record("evicted", evicted);
        if evicted > 0 {
            tartan_telemetry::metrics().record_proof_cache_count("evict", evicted);
        }
    }

    /// Drops the cached proof of `(did, rkey)`.
    pub fn drop_record(&self, did: &str, rkey: &str) {
        let span = tracing::info_span!(
            "proof_cache.drop_record",
            did,
            rkey,
            evicted = tracing::field::Empty,
        );
        let _entered = span.enter();
        let removed = {
            let mut state = self.lock();
            if let Some((_, bytes)) = state.entries.remove(&(did.to_owned(), rkey.to_owned())) {
                state.total_bytes = state.total_bytes.saturating_sub(bytes);
                true
            } else {
                false
            }
        };
        span.record("evicted", u64::from(removed));
        if removed {
            tartan_telemetry::metrics().record_proof_cache("evict");
        }
    }

    /// How many entries are cached.
    pub fn len(&self) -> usize {
        self.lock().entries.len()
    }

    /// Whether nothing is cached.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Approximate total bytes currently held in the cache.
    pub fn total_bytes(&self) -> usize {
        self.lock().total_bytes
    }

    /// Returns a fresh cached proof for `(did, rkey)`, or coalesces concurrent misses onto a
    /// single in-flight `fetch` call (single-flight).
    pub async fn get_or_fetch<F, Fut>(
        &self,
        did: &str,
        rkey: &str,
        now_ms: i64,
        fetch: F,
    ) -> Result<CachedProof>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<CachedProof>>,
    {
        let span = tracing::info_span!(
            "proof_cache.get_or_fetch",
            did,
            rkey,
            result = tracing::field::Empty,
        );
        let span_inner = span.clone();
        async move {
            if let Some(cached) = self.get_raw(did, rkey, now_ms) {
                span_inner.record("result", "hit");
                tartan_telemetry::metrics().record_proof_cache("hit");
                return Ok(cached);
            }
            let key = (did.to_owned(), rkey.to_owned());
            loop {
                let waiter = {
                    let mut inflight = self.inflight.lock().unwrap_or_else(|e| e.into_inner());
                    if let Some(cached) = self.get_raw(did, rkey, now_ms) {
                        span_inner.record("result", "hit");
                        tartan_telemetry::metrics().record_proof_cache("hit");
                        return Ok(cached);
                    }
                    if let Some(existing) = inflight.get(&key) {
                        Some(Arc::clone(existing))
                    } else {
                        inflight.insert(key.clone(), Arc::new(Notify::new()));
                        None
                    }
                };
                if let Some(notify) = waiter {
                    notify.notified().await;
                    if let Some(cached) = self.get_raw(did, rkey, now_ms) {
                        span_inner.record("result", "coalesced");
                        tartan_telemetry::metrics().record_proof_cache("coalesced");
                        return Ok(cached);
                    }
                    // Leader failed or entry was dropped; loop to elect a new leader.
                    continue;
                }
                struct Guard<'a> {
                    inflight: &'a Mutex<HashMap<(String, String), Arc<Notify>>>,
                    key: (String, String),
                }
                impl Drop for Guard<'_> {
                    fn drop(&mut self) {
                        let notify = self
                            .inflight
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .remove(&self.key);
                        if let Some(notify) = notify {
                            notify.notify_waiters();
                        }
                    }
                }
                let _guard = Guard {
                    inflight: &self.inflight,
                    key: key.clone(),
                };
                span_inner.record("result", "miss");
                tartan_telemetry::metrics().record_proof_cache("miss");
                let fetched = fetch().await?;
                self.put(did, rkey, fetched.clone());
                return Ok(fetched);
            }
        }
        .instrument(span)
        .await
    }
}

impl ProofCache for MemoryProofCache {
    fn get(&self, did: &str, rkey: &str, now_ms: i64) -> Option<CachedProof> {
        MemoryProofCache::get(self, did, rkey, now_ms)
    }

    fn put(&self, did: &str, rkey: &str, proof: CachedProof) {
        MemoryProofCache::put(self, did, rkey, proof);
    }

    fn drop_did(&self, did: &str) {
        MemoryProofCache::drop_did(self, did);
    }

    fn drop_record(&self, did: &str, rkey: &str) {
        MemoryProofCache::drop_record(self, did, rkey);
    }

    fn len(&self) -> usize {
        MemoryProofCache::len(self)
    }

    fn total_bytes(&self) -> usize {
        MemoryProofCache::total_bytes(self)
    }
}

static DEFAULT_CACHE: OnceLock<Arc<MemoryProofCache>> = OnceLock::new();
static INSTALLED_CACHE: OnceLock<Arc<dyn ProofCache>> = OnceLock::new();

pub(crate) fn installed_proof_cache() -> Arc<dyn ProofCache> {
    if let Some(installed) = INSTALLED_CACHE.get() {
        return Arc::clone(installed);
    }
    let default = DEFAULT_CACHE.get_or_init(|| Arc::new(MemoryProofCache::default()));
    let cloned: Arc<MemoryProofCache> = Arc::clone(default);
    cloned
}

/// Installs a custom [`ProofCache`] implementation for [`crate::Services::proof_cache`] before
/// serving actors. Optional: defaults to [`proof_cache`].
pub fn install_proof_cache(cache: Arc<dyn ProofCache>) -> Result<()> {
    INSTALLED_CACHE
        .set(cache)
        .map_err(|_| anyhow::anyhow!("proof cache is already installed"))
}

/// This process's cache.
pub fn proof_cache() -> &'static MemoryProofCache {
    DEFAULT_CACHE
        .get_or_init(|| Arc::new(MemoryProofCache::default()))
        .as_ref()
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    fn proof(at: i64) -> CachedProof {
        proof_with_len(at, 3)
    }

    fn proof_with_len(at: i64, car_len: usize) -> CachedProof {
        CachedProof {
            pds: "https://pds.example".into(),
            atproto_key: "did:key:z".into(),
            car: Arc::new(vec![1; car_len]),
            fetched_at_ms: at,
        }
    }

    #[test]
    fn reuse_window_and_drops() {
        let cache = MemoryProofCache::default();
        cache.put("did:a", "r1", proof(1_000));
        cache.put("did:a", "r2", proof(1_000));
        cache.put("did:b", "r1", proof(1_000));
        assert!(cache.get("did:a", "r1", 1_000 + REUSE_MS - 1).is_some());
        assert!(cache.get("did:a", "r1", 1_000 + REUSE_MS).is_none());
        cache.drop_record("did:a", "r1");
        assert!(cache.get("did:a", "r1", 1_000).is_none());
        assert!(cache.get("did:a", "r2", 1_000).is_some());
        cache.drop_did("did:a");
        assert!(cache.get("did:a", "r2", 1_000).is_none());
        assert_eq!(cache.len(), 1);
    }

    #[test]
    fn byte_cap_evicts_oldest_and_skips_oversized_entries() {
        let sample = proof_with_len(1_000, 100);
        let one_size = sample.approx_bytes("did:a", "r1");
        // Fit at most 2 entries by byte budget.
        let cache = MemoryProofCache::with_limits(100, one_size * 2);
        cache.put("did:a", "r1", proof_with_len(1_000, 100));
        cache.put("did:a", "r2", proof_with_len(2_000, 100));
        assert_eq!(cache.len(), 2);
        assert!(cache.total_bytes() <= one_size * 2);
        // Third entry evicts r1 (oldest).
        cache.put("did:a", "r3", proof_with_len(3_000, 100));
        assert_eq!(cache.len(), 2);
        assert!(cache.get("did:a", "r1", 3_000).is_none());
        assert!(cache.get("did:a", "r2", 3_000).is_some());
        assert!(cache.get("did:a", "r3", 3_000).is_some());
        // Single entry larger than max_bytes is ignored without evicting existing entries.
        cache.put("did:a", "huge", proof_with_len(4_000, one_size * 4));
        assert!(cache.get("did:a", "huge", 4_000).is_none());
        assert_eq!(cache.len(), 2);
    }

    #[tokio::test]
    async fn single_flight_coalesces_concurrent_fetches() {
        let cache = Arc::new(MemoryProofCache::default());
        let calls = Arc::new(AtomicUsize::new(0));
        let barrier = Arc::new(tokio::sync::Barrier::new(4));
        let mut handles = Vec::new();
        for _ in 0..4 {
            let cache = Arc::clone(&cache);
            let calls = Arc::clone(&calls);
            let barrier = Arc::clone(&barrier);
            handles.push(tokio::spawn(async move {
                barrier.wait().await;
                cache
                    .get_or_fetch("did:a", "r1", 1_000, || async move {
                        calls.fetch_add(1, Ordering::SeqCst);
                        tokio::time::sleep(std::time::Duration::from_millis(30)).await;
                        Ok(proof(1_000))
                    })
                    .await
                    .expect("fetched")
            }));
        }
        for handle in handles {
            let got = handle.await.expect("joined");
            assert_eq!(got.fetched_at_ms, 1_000);
        }
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }
}
