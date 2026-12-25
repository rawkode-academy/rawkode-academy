//! Takes in an object: streams it to the bucket while hashing it, packed and unpacked.

use std::io::Read;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context;
use axum::body::{Body, Bytes};
use axum::http::StatusCode;
use futures_util::StreamExt;
use object_store::path::Path;
use object_store::{ObjectStore, ObjectStoreExt, PutPayload, WriteMultipart};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tartan_extensions::files::{ObjectRoute, Unpack};
use tokio::sync::mpsc;

use super::Failure;

/// Objects up to this size are kept in memory and stored with one put.
const BUFFER_MAX: usize = 8 * 1024 * 1024;
/// Parts of one object stored at once.
const PART_CONCURRENCY: usize = 4;
/// How long a client may send nothing.
const IDLE: Duration = Duration::from_secs(60);
/// The memory an xz object may ask for: `xz -9` needs 65 MiB.
const XZ_MEMORY: u64 = 256 * 1024 * 1024;
/// The largest Zstandard window, as a power of two: `zstd --long` uses 27.
const ZSTD_WINDOW_LOG: u32 = 27;

/// The size and SHA-256 of some bytes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Measure {
    pub(super) size: u64,
    /// In hexadecimal.
    pub(super) sha256: String,
}

/// What the host measured of an object: kept beside it, and told to the extension.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Facts {
    #[serde(flatten)]
    pub(super) packed: Measure,
    pub(super) unpacked: Measure,
}

/// Where an object goes, and what it must be.
pub(super) struct Target<'a> {
    pub(super) store: &'a Arc<dyn ObjectStore>,
    pub(super) route: &'a ObjectRoute,
    pub(super) digest: [u8; 32],
    /// Where a large one is while it arrives.
    pub(super) upload: Path,
    pub(super) path: Path,
    /// Permanent documents use these measurements. Volatile objects do not need a sidecar.
    pub(super) facts: Option<Path>,
}

/// Counts and hashes bytes.
#[derive(Default)]
struct Meter {
    size: u64,
    hasher: Sha256,
}

impl Meter {
    fn add(&mut self, bytes: &[u8]) {
        self.size += bytes.len() as u64;
        self.hasher.update(bytes);
    }

    fn finish(self) -> Measure {
        Measure {
            size: self.size,
            sha256: hex::encode(self.hasher.finalize()),
        }
    }
}

/// Where the bytes go until the whole object is known to be right.
enum Sink {
    Buffer(Vec<u8>),
    Multipart(WriteMultipart),
}

/// Stores `body` as the object `target` names, unless it is not what its name says.
pub(super) async fn take(target: &Target<'_>, body: Body) -> Result<Facts, Failure> {
    let (chunks, received) = mpsc::channel(8);
    let (unpack, max) = (target.route.unpack, target.route.max_unpacked_bytes);
    // Unpacking keeps a core busy, so it stays off the threads that answer requests.
    let unpacking = tokio::task::spawn_blocking(move || measure(received, unpack, max));
    let mut sink = Sink::Buffer(Vec::new());
    let arrived = receive(target, body, (&mut sink, chunks)).await;
    // It ends once `chunks` is dropped, however the object arrived.
    let unpacked = unpacking.await.context("unpack an object")?;
    let checked = arrived.and_then(|packed| {
        if packed.sha256 != hex::encode(target.digest) {
            return Err(Failure::new(
                StatusCode::BAD_REQUEST,
                "the file's SHA-256 is not the one in its name",
            ));
        }
        let unpacked = unpacked?;
        Ok(Facts { packed, unpacked })
    });
    match checked {
        Ok(facts) => {
            store(target, sink, &facts).await?;
            Ok(facts)
        }
        Err(failure) => {
            if let Sink::Multipart(writer) = sink
                && let Err(error) = writer.abort().await
            {
                tracing::warn!(path = %target.upload, %error, "could not abort an upload");
            }
            Err(failure)
        }
    }
}

/// Moves `body` into the sink and to the unpacking thread.
async fn receive(
    target: &Target<'_>,
    body: Body,
    (sink, chunks): (&mut Sink, mpsc::Sender<Bytes>),
) -> Result<Measure, Failure> {
    let mut meter = Meter::default();
    let mut body = body.into_data_stream();
    loop {
        let chunk = tokio::time::timeout(IDLE, body.next()).await.map_err(|_| {
            Failure::new(StatusCode::REQUEST_TIMEOUT, "the upload stopped arriving")
        })?;
        let Some(chunk) = chunk else {
            return Ok(meter.finish());
        };
        let chunk =
            chunk.map_err(|_| Failure::new(StatusCode::BAD_REQUEST, "the upload was cut off"))?;
        meter.add(&chunk);
        if meter.size > target.route.max_bytes {
            return Err(too_large(target.route.max_bytes));
        }
        write(target, sink, &chunk).await?;
        // A closed channel means that it does not unpack; the digest check comes first, so that
        // a damaged upload is reported as one.
        let _ = chunks.send(chunk).await;
    }
}

pub(super) fn too_large(max: u64) -> Failure {
    Failure::new(
        StatusCode::PAYLOAD_TOO_LARGE,
        format!("the largest file accepted here is {max} bytes"),
    )
}

async fn write(target: &Target<'_>, sink: &mut Sink, chunk: &Bytes) -> Result<(), Failure> {
    if let Sink::Buffer(buffer) = sink {
        buffer.extend_from_slice(chunk);
        if buffer.len() <= BUFFER_MAX {
            return Ok(());
        }
        let upload = target.store.put_multipart(&target.upload).await;
        let mut writer = WriteMultipart::new(upload.context("start an upload")?);
        writer.write(buffer);
        *sink = Sink::Multipart(writer);
        return Ok(());
    }
    if let Sink::Multipart(writer) = sink {
        let ready = writer.wait_for_capacity(PART_CONCURRENCY).await;
        ready.context("store a part")?;
        writer.write(chunk);
    }
    Ok(())
}

async fn store(target: &Target<'_>, sink: Sink, facts: &Facts) -> Result<(), Failure> {
    // The facts come first: an object that can be read always has them.
    if let Some(path) = &target.facts {
        let json = serde_json::to_vec(facts).context("an object's facts")?;
        target
            .store
            .put(path, PutPayload::from(json))
            .await
            .context("store an object's facts")?;
    }
    match sink {
        Sink::Buffer(buffer) => {
            let stored = target
                .store
                .put(&target.path, PutPayload::from(buffer))
                .await;
            stored.context("store an object")?;
        }
        Sink::Multipart(writer) => {
            writer.finish().await.context("finish an upload")?;
            let copied = target.store.copy(&target.upload, &target.path).await;
            copied.context("move an upload into place")?;
            if let Err(error) = target.store.delete(&target.upload).await {
                tracing::warn!(path = %target.upload, %error, "could not delete a finished upload");
            }
        }
    }
    Ok(())
}

/// Reads the chunks a channel brings.
struct Chunks {
    received: mpsc::Receiver<Bytes>,
    current: Bytes,
}

impl Read for Chunks {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        while self.current.is_empty() {
            match self.received.blocking_recv() {
                Some(chunk) => self.current = chunk,
                None => return Ok(0),
            }
        }
        let len = buffer.len().min(self.current.len());
        buffer[..len].copy_from_slice(&self.current.split_to(len));
        Ok(len)
    }
}

/// The size and digest of what arrives, unpacked.
fn measure(received: mpsc::Receiver<Bytes>, unpack: Unpack, max: u64) -> Result<Measure, Failure> {
    let chunks = Chunks {
        received,
        current: Bytes::new(),
    };
    let broken = |error: std::io::Error| {
        Failure::new(
            StatusCode::BAD_REQUEST,
            format!("the file does not unpack: {error}"),
        )
    };
    let mut reader: Box<dyn Read> = match unpack {
        Unpack::None => Box::new(chunks),
        Unpack::Xz => {
            let decoder = liblzma::stream::Stream::new_stream_decoder(
                XZ_MEMORY,
                liblzma::stream::CONCATENATED,
            )
            .map_err(|error| broken(error.into()))?;
            Box::new(liblzma::read::XzDecoder::new_stream(chunks, decoder))
        }
        Unpack::Zstd => {
            let mut decoder = zstd::stream::read::Decoder::new(chunks).map_err(broken)?;
            decoder.window_log_max(ZSTD_WINDOW_LOG).map_err(broken)?;
            Box::new(decoder)
        }
    };
    let mut meter = Meter::default();
    let mut buffer = vec![0u8; 128 * 1024];
    loop {
        let len = reader.read(&mut buffer).map_err(broken)?;
        if len == 0 {
            return Ok(meter.finish());
        }
        meter.add(&buffer[..len]);
        if meter.size > max {
            return Err(Failure::new(
                StatusCode::PAYLOAD_TOO_LARGE,
                format!("the file unpacks to more than {max} bytes"),
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use object_store::memory::InMemory;
    use tartan_extensions::files::sha256;

    use super::*;

    fn route(unpack: Unpack) -> ObjectRoute {
        ObjectRoute {
            path: "{sha256.hex}".to_owned(),
            content_type: "application/octet-stream".to_owned(),
            unpack,
            max_bytes: 20 * 1024 * 1024,
            max_unpacked_bytes: 40 * 1024 * 1024,
        }
    }

    /// Stores `sent` under `digest` and answers the outcome and what the bucket holds.
    async fn take_in(
        unpack: Unpack,
        digest: [u8; 32],
        sent: Vec<u8>,
    ) -> (Result<Facts, Failure>, Vec<(String, u64)>) {
        let store: Arc<dyn ObjectStore> = Arc::new(InMemory::new());
        let target = Target {
            store: &store,
            route: &route(unpack),
            digest,
            upload: Path::from("upload"),
            path: Path::from("object"),
            facts: Some(Path::from("facts")),
        };
        let chunks: Vec<std::io::Result<Bytes>> = sent
            .chunks(300_000)
            .map(|chunk| Ok(Bytes::copy_from_slice(chunk)))
            .collect();
        let taken = take(
            &target,
            Body::from_stream(futures_util::stream::iter(chunks)),
        )
        .await;
        let mut held: Vec<(String, u64)> = store
            .list(None)
            .map(|found| found.expect("listed"))
            .map(|found| (found.location.to_string(), found.size))
            .collect()
            .await;
        held.sort();
        (taken, held)
    }

    fn noise(len: usize) -> Vec<u8> {
        let mut bytes = vec![0; len];
        getrandom::fill(&mut bytes).expect("randomness");
        bytes
    }

    #[tokio::test]
    async fn measures_packed_and_unpacked_bytes() {
        for size in [0, 1000, 12 * 1024 * 1024] {
            let content = noise(size);
            for unpack in [Unpack::None, Unpack::Xz, Unpack::Zstd] {
                let packed = match unpack {
                    Unpack::None => content.clone(),
                    Unpack::Xz => liblzma::encode_all(&content[..], 0).expect("xz"),
                    Unpack::Zstd => zstd::encode_all(&content[..], 1).expect("zstd"),
                };
                let (taken, held) = take_in(unpack, sha256(&packed), packed.clone()).await;
                let facts = taken.expect("stored");
                assert_eq!(facts.packed.size, packed.len() as u64);
                assert_eq!(facts.unpacked.size, size as u64);
                assert_eq!(facts.unpacked.sha256, hex::encode(sha256(&content)));
                let names: Vec<&str> = held.iter().map(|(name, _)| name.as_str()).collect();
                assert_eq!(names, ["facts", "object"]);
                assert_eq!(held[1].1, packed.len() as u64);
            }
        }
    }

    #[tokio::test]
    async fn stores_nothing_it_cannot_vouch_for() {
        let refused = async |unpack, digest, sent| {
            let (taken, held) = take_in(unpack, digest, sent).await;
            assert_eq!(held, [], "nothing is stored");
            let failure = taken.expect_err("refused");
            (failure.status, failure.message)
        };
        let large = noise(12 * 1024 * 1024);
        for sent in [b"other".to_vec(), large.clone()] {
            let (status, message) = refused(Unpack::None, [0; 32], sent).await;
            assert_eq!(status, StatusCode::BAD_REQUEST);
            assert!(message.contains("SHA-256"), "{message}");
        }
        for unpack in [Unpack::Xz, Unpack::Zstd] {
            let (status, message) = refused(unpack, sha256(&large), large.clone()).await;
            assert_eq!(status, StatusCode::BAD_REQUEST);
            assert!(message.contains("unpack"), "{message}");
        }
        // Cut short, but with the digest of what is left.
        let mut cut = zstd::encode_all(&noise(1000)[..], 1).expect("zstd");
        cut.truncate(500);
        let (_, message) = refused(Unpack::Zstd, sha256(&cut), cut).await;
        assert!(message.contains("unpack"), "{message}");
        // Small files that unpack to more than is allowed.
        let zeros = vec![0u8; 41 * 1024 * 1024];
        for (unpack, bomb) in [
            (Unpack::Zstd, zstd::encode_all(&zeros[..], 1).expect("zstd")),
            (Unpack::Xz, liblzma::encode_all(&zeros[..], 0).expect("xz")),
        ] {
            let (status, _) = refused(unpack, sha256(&bomb), bomb).await;
            assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
        }
        let (status, _) = refused(Unpack::None, [0; 32], vec![0; 21 * 1024 * 1024]).await;
        assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    }
}
