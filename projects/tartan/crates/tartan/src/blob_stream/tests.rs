use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;

use futures_util::TryStreamExt as _;
use object_store::memory::InMemory;
use object_store::{
    CopyOptions, GetResult, GetResultPayload, ListResult, MultipartUpload, ObjectMeta,
    PutMultipartOptions, PutOptions, PutPayload, PutResult,
};
use tokio::time::{Instant, sleep};

use super::*;

const MIB: u64 = 1024 * 1024;
/// How long a request waits for its first byte, and then for each MiB: about 15 MB/s.
const FIRST_BYTE: Duration = Duration::from_millis(200);
const PER_MIB: Duration = Duration::from_millis(70);

/// A store that sends each request at most so fast, as R2 does.
#[derive(Debug, Default)]
struct SlowRequests {
    inner: InMemory,
    requests: AtomicUsize,
    sent: Arc<AtomicU64>,
}

impl std::fmt::Display for SlowRequests {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "SlowRequests({})", self.inner)
    }
}

#[async_trait::async_trait]
impl ObjectStore for SlowRequests {
    async fn put_opts(
        &self,
        location: &Path,
        payload: PutPayload,
        opts: PutOptions,
    ) -> object_store::Result<PutResult> {
        self.inner.put_opts(location, payload, opts).await
    }

    async fn put_multipart_opts(
        &self,
        location: &Path,
        opts: PutMultipartOptions,
    ) -> object_store::Result<Box<dyn MultipartUpload>> {
        self.inner.put_multipart_opts(location, opts).await
    }

    async fn get_opts(
        &self,
        location: &Path,
        options: GetOptions,
    ) -> object_store::Result<GetResult> {
        self.requests.fetch_add(1, Ordering::SeqCst);
        sleep(FIRST_BYTE).await;
        let mut result = self.inner.get_opts(location, options).await?;
        let range = result.range.clone();
        let whole = self.inner.get_range(location, range.clone()).await?;
        let sent = self.sent.clone();
        let starts = (0..whole.len()).step_by(MIB as usize);
        let chunks = futures_util::stream::iter(starts).then(move |start| {
            let chunk = whole.slice(start..whole.len().min(start + MIB as usize));
            let sent = sent.clone();
            async move {
                sleep(PER_MIB).await;
                sent.fetch_add(chunk.len() as u64, Ordering::SeqCst);
                Ok(chunk)
            }
        });
        result.payload = GetResultPayload::Stream(chunks.boxed());
        Ok(result)
    }

    fn delete_stream(
        &self,
        locations: BoxStream<'static, object_store::Result<Path>>,
    ) -> BoxStream<'static, object_store::Result<Path>> {
        self.inner.delete_stream(locations)
    }

    fn list(&self, prefix: Option<&Path>) -> BoxStream<'static, object_store::Result<ObjectMeta>> {
        self.inner.list(prefix)
    }

    async fn list_with_delimiter(&self, prefix: Option<&Path>) -> object_store::Result<ListResult> {
        self.inner.list_with_delimiter(prefix).await
    }

    async fn copy_opts(
        &self,
        from: &Path,
        to: &Path,
        options: CopyOptions,
    ) -> object_store::Result<()> {
        self.inner.copy_opts(from, to, options).await
    }
}

/// A store holding a blob of `size` bytes, no two MiB of them alike.
async fn stored(size: u64) -> (Arc<SlowRequests>, Path, Bytes) {
    let content: Bytes = (0..size)
        .map(|at| (at % 251) as u8 ^ (at / MIB) as u8)
        .collect::<Vec<u8>>()
        .into();
    let store = Arc::new(SlowRequests::default());
    let path = Path::from("blob");
    store
        .put(&path, content.clone().into())
        .await
        .expect("store the blob");
    (store, path, content)
}

async fn read(download: impl Stream<Item = object_store::Result<Bytes>>) -> Vec<u8> {
    let chunks: Vec<Bytes> = download.try_collect().await.expect("read the blob");
    chunks.concat()
}

#[tokio::test(start_paused = true)]
async fn a_blob_arrives_whole_and_in_order() {
    for size in [1, PIECE, PIECE + 1, 3 * PIECE, 12 * PIECE + 7] {
        let (store, path, content) = stored(size).await;
        let room = ReadAhead::default();
        let got = read(stream(store, path, size, &room)).await;
        assert!(got == content, "{size} bytes");
        assert_eq!(room.0.available_permits(), PIECES, "{size} bytes");
    }
}

#[tokio::test(start_paused = true)]
async fn a_large_blob_arrives_several_times_faster_than_one_request_sends_it() {
    let size = 256 * MIB;
    let (store, path, _) = stored(size).await;
    let start = Instant::now();
    read(store.get(&path).await.expect("get").into_stream()).await;
    let one_request = start.elapsed();

    let start = Instant::now();
    read(stream(store, path, size, &ReadAhead::default())).await;
    let pieces = start.elapsed();
    assert!(
        pieces * 4 < one_request,
        "{pieces:?} instead of {one_request:?}"
    );
}

#[tokio::test(start_paused = true)]
async fn downloads_share_one_limit_and_finish_without_room() {
    let size = 80 * MIB;
    let (store, path, content) = stored(size).await;
    let room = ReadAhead::default();
    // These take their first piece and then stop reading, with whatever they hold.
    let mut stuck = Vec::new();
    for _ in 0..PIECES {
        let mut download = Box::pin(stream(store.clone(), path.clone(), size, &room));
        let first = download.next().await.expect("a chunk").expect("read");
        stuck.push((download, first));
    }
    sleep(Duration::from_secs(60)).await;
    assert_eq!(room.0.available_permits(), 0, "the room is used up");

    let got = read(stream(store, path, size, &room)).await;
    assert!(
        got == content,
        "a download without room gets the same bytes"
    );

    drop(stuck);
    tokio::task::yield_now().await;
    assert_eq!(room.0.available_permits(), PIECES, "all room is given back");
}

#[tokio::test(start_paused = true)]
async fn a_client_that_stops_reading_stops_the_reads() {
    let size = 256 * MIB;
    let (store, path, _) = stored(size).await;
    let room = ReadAhead::default();
    let mut download = Box::pin(stream(store.clone(), path, size, &room));
    let first = download.next().await.expect("a chunk").expect("read");
    sleep(Duration::from_secs(60)).await;
    let sent = store.sent.load(Ordering::SeqCst);
    assert!(sent <= 5 * PIECE, "{sent} bytes read for one piece sent");
    sleep(Duration::from_secs(600)).await;
    assert_eq!(store.sent.load(Ordering::SeqCst), sent);

    // A client that takes a piece now and then keeps few waiting.
    let requests = store.requests.load(Ordering::SeqCst);
    drop(first);
    drop(download.next().await.expect("a chunk").expect("read"));
    sleep(Duration::from_secs(60)).await;
    assert!(store.requests.load(Ordering::SeqCst) <= requests + 1);
}

#[tokio::test(start_paused = true)]
async fn a_client_that_goes_away_stops_the_reads() {
    let size = 256 * MIB;
    let (store, path, _) = stored(size).await;
    let room = ReadAhead::default();
    let mut download = Box::pin(stream(store.clone(), path, size, &room));
    drop(download.next().await.expect("a chunk").expect("read"));
    assert!(room.0.available_permits() < PIECES);
    drop(download);
    tokio::task::yield_now().await;
    let (requests, sent) = (
        store.requests.load(Ordering::SeqCst),
        store.sent.load(Ordering::SeqCst),
    );
    assert_eq!(room.0.available_permits(), PIECES);
    sleep(Duration::from_secs(60)).await;
    assert_eq!(store.requests.load(Ordering::SeqCst), requests);
    assert_eq!(store.sent.load(Ordering::SeqCst), sent);
}

#[tokio::test(start_paused = true)]
async fn a_failed_read_ends_the_download_with_an_error() {
    let (store, path, _) = stored(2 * PIECE).await;
    // The blob is shorter than the size it was announced with.
    let result: Result<Vec<Bytes>, _> = stream(store, path, 4 * PIECE, &ReadAhead::default())
        .try_collect()
        .await;
    assert!(result.is_err());
}
