//! Volatile binary files for extensions. Readers use the ordinary repository ACL.
//! Only named push jobs can populate a cache, including when the caller is an owner.

use std::collections::BTreeSet;
use std::time::Duration;

use anyhow::Context;
use axum::extract::Request;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use futures_util::TryStreamExt as _;
use object_store::{ObjectStore, ObjectStoreExt, PutPayload, path::Path};
use tartan_extensions::files::{CacheEntry, ObjectRoute, Unpack};

use super::{Failure, Visit, job, limited};

pub(super) const BINARY: &str = "application/octet-stream";
const MAX_RECORD: u64 = 1024 * 1024;
const MAX_OBJECT: u64 = 256 * 1024 * 1024;
const MAX_FILES: usize = 4096;

impl Visit<'_> {
    pub(super) async fn put_cache(
        &self,
        entry: CacheEntry,
        request: Request,
    ) -> Result<Response, Failure> {
        let job = job(
            self.state,
            request.headers(),
            (&self.claim.files.prefix, self.repo),
        )
        .ok_or_else(|| {
            Failure::new(
                StatusCode::UNAUTHORIZED,
                "cache uploads require a job token for this repository and cache",
            )
        })?;
        if job.event != "push"
            || !job
                .ref_name
                .strip_prefix("refs/heads/")
                .is_some_and(|branch| self.claim.branches.iter().any(|b| b == branch))
        {
            return Err(Failure::new(
                StatusCode::FORBIDDEN,
                "only pushes to a listed branch may populate this cache",
            ));
        }
        let limit = self.claim.cache_limit.ok_or_else(|| {
            Failure::new(
                StatusCode::FORBIDDEN,
                "a cache capacity must be configured before writing",
            )
        })?;
        let _turn = self.files.uploads.acquire().await.context("a turn")?;
        let path = self.location("cache", self.path);
        match entry {
            CacheEntry::Object(digest) => {
                let max_bytes = limit.min(MAX_OBJECT);
                let route = ObjectRoute {
                    path: self.path.to_owned(),
                    content_type: BINARY.to_owned(),
                    unpack: Unpack::None,
                    max_bytes,
                    max_unpacked_bytes: max_bytes,
                };
                self.put_object(&route, digest, request).await?;
            }
            CacheEntry::Record => {
                let max = limit.min(MAX_RECORD) as usize;
                let bytes = tokio::time::timeout(Duration::from_secs(30), limited(request, max))
                    .await
                    .map_err(|_| {
                        Failure::new(StatusCode::REQUEST_TIMEOUT, "cache record upload timed out")
                    })??;
                self.files
                    .store
                    .put(&path, PutPayload::from(bytes))
                    .await
                    .context("store a cache record")?;
            }
        }
        let root = self.location("cache", "");
        if let Err(error) = retain(self.files.store.as_ref(), &root, limit, MAX_FILES).await {
            // A failed capacity check must not turn into an unaccounted successful upload.
            let _ = remove(self.files.store.as_ref(), &path).await;
            return Err(error.context("enforce cache capacity").into());
        }
        Ok(StatusCode::CREATED.into_response())
    }
}

/// Bound both the number of entries and their combined size. Keep only the newest fitting
/// suffix while streaming the listing, so even recovery after an interrupted write needs at
/// most one cache's worth of metadata. Each successful writer reconciles the shared store.
/// Concurrent writes can briefly exceed the target. A race with another eviction is a miss.
async fn retain(
    store: &dyn ObjectStore,
    root: &Path,
    limit: u64,
    files: usize,
) -> anyhow::Result<()> {
    let mut objects = store.list(Some(root));
    let mut kept = BTreeSet::new();
    let mut bytes = 0_u64;
    let mut cutoff = None;
    while let Some(object) = objects.try_next().await? {
        // Listings are ordered by path. An older object discovered later cannot
        // displace a newer one that has already been evicted.
        let key = (object.last_modified, object.location, object.size);
        if cutoff.as_ref().is_some_and(|old| key <= *old) {
            remove(store, &key.1).await?;
            continue;
        }
        bytes = bytes
            .checked_add(object.size)
            .context("cache size overflow")?;
        kept.insert(key);
        while kept.len() > files || bytes > limit {
            let oldest = kept.pop_first().context("cache accounting")?;
            remove(store, &oldest.1).await?;
            bytes -= oldest.2;
            cutoff = Some(oldest);
        }
    }
    Ok(())
}

async fn remove(store: &dyn ObjectStore, path: &Path) -> anyhow::Result<()> {
    match store.delete(path).await {
        Ok(()) | Err(object_store::Error::NotFound { .. }) => Ok(()),
        Err(error) => Err(error.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use object_store::memory::InMemory;

    #[tokio::test]
    async fn capacity_is_shared_by_both_directories_but_private_to_one_installation() {
        let store = InMemory::new();
        let root = Path::from("files/a/cache");
        let first = Path::from("files/a/cache/cas/first");
        let second = Path::from("files/a/cache/ac/second");
        let third = Path::from("files/a/cache/cas/third");
        let other = Path::from("files/b/cache/cas/first");
        let permanent = Path::from("files/a/objects/one");
        for path in [&first, &second, &third, &other, &permanent] {
            store
                .put(path, PutPayload::from("xy"))
                .await
                .expect("write");
        }
        retain(&store, &root, 4, 3).await.expect("byte limit");
        assert!(store.head(&first).await.is_err());
        assert!(store.head(&second).await.is_ok());
        retain(&store, &root, 4, 1).await.expect("file limit");
        assert!(store.head(&second).await.is_err());
        for path in [third, other, permanent] {
            assert!(store.head(&path).await.is_ok());
        }
        remove(&store, &first).await.expect("already evicted");
    }
}
