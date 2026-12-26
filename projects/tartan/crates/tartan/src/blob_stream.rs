//! Streams a large blob from the object store faster than one request for it can.
//!
//! The store sends each request about 15 MB/s, however much more the gateway and its network can
//! carry. So a large blob is read in pieces, several at once, and sent in order. The pieces that
//! are read but not sent yet are held in memory, which [`ReadAhead`] limits for all downloads
//! together. A download that finds no room left goes on with one request at a time, as slow as
//! the store, and holds next to nothing.

use std::collections::VecDeque;
use std::ops::Range;
use std::sync::Arc;

use axum::body::Bytes;
use futures_util::StreamExt as _;
use futures_util::stream::{BoxStream, Stream};
use object_store::path::Path;
use object_store::{GetOptions, ObjectStore, ObjectStoreExt as _};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio_util::task::AbortOnDropHandle;
use tracing::Instrument as _;

/// How much of a blob one request reads. A smaller blob is read with a single request.
pub(crate) const PIECE: u64 = 8 * 1024 * 1024;
/// How many pieces one download may have waiting, and how many it starts with.
const MOST_AHEAD: usize = 8;
const FIRST_AHEAD: usize = 2;
/// How many pieces all downloads together may hold: 256 MiB.
const PIECES: usize = 32;
/// How much a download without room for pieces reads before it looks for room again.
const UNHELD: u64 = 8 * PIECE;

/// The room for pieces that all downloads share. Cloning is cheap.
#[derive(Clone, Debug)]
pub(crate) struct ReadAhead(Arc<Semaphore>);

impl Default for ReadAhead {
    fn default() -> Self {
        Self(Arc::new(Semaphore::new(PIECES)))
    }
}

/// A piece in memory. It takes up room until its last byte is sent.
struct Piece {
    bytes: Bytes,
    _room: OwnedSemaphorePermit,
}

impl AsRef<[u8]> for Piece {
    fn as_ref(&self) -> &[u8] {
        &self.bytes
    }
}

type Reading = AbortOnDropHandle<object_store::Result<Bytes>>;

/// One download. Dropping it stops its reads.
struct Download {
    store: Arc<dyn ObjectStore>,
    path: Path,
    room: Arc<Semaphore>,
    /// The part of the blob that nothing reads yet.
    rest: Range<u64>,
    ahead: VecDeque<Reading>,
    most_ahead: usize,
    /// The request a download without room for pieces passes on as it arrives.
    unheld: Option<BoxStream<'static, object_store::Result<Bytes>>>,
}

/// The `size` bytes of the blob at `path`.
pub(crate) fn stream(
    store: Arc<dyn ObjectStore>,
    path: Path,
    size: u64,
    read_ahead: &ReadAhead,
) -> impl Stream<Item = object_store::Result<Bytes>> + Send + 'static {
    let download = Download {
        store,
        path,
        room: read_ahead.0.clone(),
        rest: 0..size,
        ahead: VecDeque::new(),
        most_ahead: FIRST_AHEAD,
        unheld: None,
    };
    futures_util::stream::try_unfold(download, |mut download| async move {
        Ok(download.next().await?.map(|bytes| (bytes, download)))
    })
}

impl Download {
    /// The next bytes to send, or `None` after the last.
    async fn next(&mut self) -> object_store::Result<Option<Bytes>> {
        loop {
            if let Some(unheld) = &mut self.unheld {
                match unheld.next().await {
                    Some(bytes) => return bytes.map(Some),
                    None => self.unheld = None,
                }
            }
            self.read_ahead();
            if let Some(piece) = self.ahead.pop_front() {
                // A piece that isn't here yet means the store is slower than the client, so more
                // requests help. A slow client keeps the few it started with.
                if !piece.is_finished() {
                    self.most_ahead = (self.most_ahead * 2).min(MOST_AHEAD);
                    self.read_ahead();
                }
                return match piece.await {
                    Ok(bytes) => bytes.map(Some),
                    Err(source) => Err(object_store::Error::JoinError { source }),
                };
            }
            if self.rest.is_empty() {
                return Ok(None);
            }
            let range = self.take(UNHELD);
            let options = GetOptions::new().with_range(Some(range));
            let read = self.store.get_opts(&self.path, options).await?;
            self.unheld = Some(read.into_stream());
        }
    }

    /// Starts reading pieces, as many as this download may have waiting and there is room for.
    fn read_ahead(&mut self) {
        while self.ahead.len() < self.most_ahead && !self.rest.is_empty() {
            let Ok(room) = self.room.clone().try_acquire_owned() else {
                return;
            };
            let range = self.take(PIECE);
            let (store, path) = (self.store.clone(), self.path.clone());
            // Its own task, so that a client that is slow to take one piece doesn't let the
            // requests for the next ones time out.
            let read = async move {
                let bytes = store.get_range(&path, range).await?;
                Ok(Bytes::from_owner(Piece { bytes, _room: room }))
            };
            self.ahead
                .push_back(AbortOnDropHandle::new(tokio::spawn(read.in_current_span())));
        }
    }

    /// Takes up to `most` bytes off the part that nothing reads yet.
    fn take(&mut self, most: u64) -> Range<u64> {
        let start = self.rest.start;
        self.rest.start = self.rest.end.min(start + most);
        start..self.rest.start
    }
}

#[cfg(test)]
mod tests;
