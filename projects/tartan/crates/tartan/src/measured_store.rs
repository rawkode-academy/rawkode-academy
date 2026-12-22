//! An object store that traces and times every request it passes on.

use std::fmt;
use std::ops::Range;
use std::sync::Arc;
use std::time::Instant;

use async_trait::async_trait;
use axum::body::Bytes;
use futures_util::StreamExt as _;
use futures_util::stream::BoxStream;
use object_store::path::Path;
use object_store::{
    CopyOptions, GetOptions, GetResult, GetResultPayload, ListResult, MultipartUpload, ObjectMeta,
    ObjectStore, PutMultipartOptions, PutOptions, PutPayload, PutResult, RenameOptions, Result,
    UploadPart,
};
use tracing::{Instrument as _, Span, field};

/// Passes every request on to `inner`, recording `tartan.object_store.duration` and
/// `tartan.object_store.io`.
#[derive(Debug)]
pub struct MeasuredStore {
    inner: Arc<dyn ObjectStore>,
}

impl MeasuredStore {
    /// Measures requests to `inner`.
    pub fn new(inner: Arc<dyn ObjectStore>) -> Self {
        Self { inner }
    }
}

impl fmt::Display for MeasuredStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.inner.fmt(f)
    }
}

/// What an object is for: the first segment of its path. There are a handful of them.
fn area(path: &Path) -> String {
    path.parts()
        .next()
        .map_or_else(|| "root".to_owned(), |part| part.as_ref().to_owned())
}

/// A request in progress, recorded as `cancelled` when it is dropped before it ends.
struct Request {
    op: &'static str,
    area: String,
    span: Span,
    started: Instant,
    ended: bool,
}

impl Request {
    fn start(op: &'static str, path: &Path) -> Self {
        Self {
            op,
            area: area(path),
            span: tracing::info_span!(
                "object_store.request",
                otel.name = %format_args!("object_store {op}"),
                otel.kind = "client",
                op,
                path = %path,
                bytes = field::Empty,
                outcome = field::Empty,
                otel.status_code = field::Empty,
            ),
            started: Instant::now(),
            ended: false,
        }
    }

    async fn run<T>(mut self, future: impl Future<Output = Result<T>>) -> Result<T> {
        let result = future.instrument(self.span.clone()).await;
        self.end(outcome(&result));
        result
    }

    fn moved(&self, direction: &'static str, bytes: u64) {
        self.span.record("bytes", bytes);
        tartan_telemetry::metrics().record_object_store_io(direction, &self.area, bytes);
    }

    fn end(&mut self, outcome: &'static str) {
        if std::mem::replace(&mut self.ended, true) {
            return;
        }
        self.span.record("outcome", outcome);
        if outcome == "error" {
            self.span.record("otel.status_code", "ERROR");
        }
        tartan_telemetry::metrics().record_object_store(
            self.op,
            &self.area,
            outcome,
            self.started.elapsed(),
        );
    }
}

impl Drop for Request {
    fn drop(&mut self) {
        self.end("cancelled");
    }
}

/// How a request ended. An absent object or an unmet condition is an answer, not a failure.
fn outcome<T>(result: &Result<T>) -> &'static str {
    match result {
        Ok(_) => "ok",
        Err(object_store::Error::NotFound { .. }) => "not_found",
        Err(
            object_store::Error::AlreadyExists { .. }
            | object_store::Error::Precondition { .. }
            | object_store::Error::NotModified { .. },
        ) => "precondition",
        Err(_) => "error",
    }
}

#[async_trait]
impl ObjectStore for MeasuredStore {
    async fn put_opts(
        &self,
        location: &Path,
        payload: PutPayload,
        opts: PutOptions,
    ) -> Result<PutResult> {
        let request = Request::start("put", location);
        request.moved("write", payload.content_length() as u64);
        request
            .run(self.inner.put_opts(location, payload, opts))
            .await
    }

    async fn put_multipart_opts(
        &self,
        location: &Path,
        opts: PutMultipartOptions,
    ) -> Result<Box<dyn MultipartUpload>> {
        let upload = Request::start("multipart_create", location)
            .run(self.inner.put_multipart_opts(location, opts))
            .await?;
        Ok(Box::new(MeasuredUpload {
            upload,
            location: location.clone(),
        }))
    }

    async fn get_opts(&self, location: &Path, options: GetOptions) -> Result<GetResult> {
        let op = if options.head { "head" } else { "get" };
        let mut request = Request::start(op, location);
        let span = request.span.clone();
        let mut result = match self
            .inner
            .get_opts(location, options)
            .instrument(span)
            .await
        {
            Ok(result) => result,
            Err(error) => {
                let result = Err(error);
                request.end(outcome(&result));
                return result;
            }
        };
        if op == "head" {
            request.end("ok");
            return Ok(result);
        }
        // Reading the object is most of the wait, so the request ends with its body.
        result.payload = match result.payload {
            GetResultPayload::Stream(body) => GetResultPayload::Stream(
                Reading {
                    body,
                    request,
                    read: 0,
                }
                .into_stream(),
            ),
            other => {
                request.end("ok");
                other
            }
        };
        Ok(result)
    }

    async fn get_ranges(&self, location: &Path, ranges: &[Range<u64>]) -> Result<Vec<Bytes>> {
        let request = Request::start("get_ranges", location);
        request.moved("read", ranges.iter().map(|r| r.end - r.start).sum());
        request.run(self.inner.get_ranges(location, ranges)).await
    }

    fn delete_stream(
        &self,
        locations: BoxStream<'static, Result<Path>>,
    ) -> BoxStream<'static, Result<Path>> {
        let request = Request::start("delete", &Path::default());
        until_end(self.inner.delete_stream(locations), request)
    }

    fn list(&self, prefix: Option<&Path>) -> BoxStream<'static, Result<ObjectMeta>> {
        let request = Request::start("list", prefix.unwrap_or(&Path::default()));
        until_end(self.inner.list(prefix), request)
    }

    fn list_with_offset(
        &self,
        prefix: Option<&Path>,
        offset: &Path,
    ) -> BoxStream<'static, Result<ObjectMeta>> {
        let request = Request::start("list", prefix.unwrap_or(&Path::default()));
        until_end(self.inner.list_with_offset(prefix, offset), request)
    }

    async fn list_with_delimiter(&self, prefix: Option<&Path>) -> Result<ListResult> {
        Request::start("list", prefix.unwrap_or(&Path::default()))
            .run(self.inner.list_with_delimiter(prefix))
            .await
    }

    async fn copy_opts(&self, from: &Path, to: &Path, options: CopyOptions) -> Result<()> {
        Request::start("copy", to)
            .run(self.inner.copy_opts(from, to, options))
            .await
    }

    async fn rename_opts(&self, from: &Path, to: &Path, options: RenameOptions) -> Result<()> {
        Request::start("rename", to)
            .run(self.inner.rename_opts(from, to, options))
            .await
    }
}

/// An object's body as it is read. A reader that stops early has cancelled the request.
struct Reading {
    body: BoxStream<'static, Result<Bytes>>,
    request: Request,
    read: u64,
}

impl Reading {
    fn into_stream(self) -> BoxStream<'static, Result<Bytes>> {
        futures_util::stream::unfold(self, |mut reading| async move {
            let span = reading.request.span.clone();
            let chunk = reading.body.next().instrument(span).await;
            match &chunk {
                Some(Ok(bytes)) => reading.read += bytes.len() as u64,
                Some(result @ Err(_)) => reading.request.end(outcome(result)),
                None => {
                    reading.request.moved("read", reading.read);
                    reading.request.end("ok");
                }
            }
            chunk.map(|chunk| (chunk, reading))
        })
        .boxed()
    }
}

/// `stream`, ending `request` with it.
fn until_end<T: Send + 'static>(
    stream: BoxStream<'static, Result<T>>,
    request: Request,
) -> BoxStream<'static, Result<T>> {
    futures_util::stream::unfold((stream, request), |(mut stream, mut request)| async move {
        let item = stream.next().instrument(request.span.clone()).await;
        match &item {
            Some(Ok(_)) => {}
            Some(result @ Err(_)) => request.end(outcome(result)),
            None => request.end("ok"),
        }
        item.map(|item| (item, (stream, request)))
    })
    .boxed()
}

/// A multipart upload whose parts are requests of their own.
#[derive(Debug)]
struct MeasuredUpload {
    upload: Box<dyn MultipartUpload>,
    location: Path,
}

#[async_trait]
impl MultipartUpload for MeasuredUpload {
    fn put_part(&mut self, data: PutPayload) -> UploadPart {
        let request = Request::start("multipart_part", &self.location);
        request.moved("write", data.content_length() as u64);
        Box::pin(request.run(self.upload.put_part(data)))
    }

    async fn complete(&mut self) -> Result<PutResult> {
        Request::start("multipart_complete", &self.location)
            .run(self.upload.complete())
            .await
    }

    async fn abort(&mut self) -> Result<()> {
        Request::start("multipart_abort", &self.location)
            .run(self.upload.abort())
            .await
    }
}

#[cfg(test)]
mod tests {
    use object_store::ObjectStoreExt as _;
    use object_store::memory::InMemory;

    use super::*;

    #[tokio::test]
    async fn objects_pass_through_unchanged() {
        let store = MeasuredStore::new(Arc::new(InMemory::new()));
        let path = Path::from("packages/issues/component.wasm");
        store.put(&path, "hello".into()).await.expect("put");
        let read = store.get(&path).await.expect("get");
        assert_eq!(read.meta.size, 5);
        assert_eq!(&read.bytes().await.expect("bytes")[..], b"hello");
        assert_eq!(
            &store.get_range(&path, 1..3).await.expect("range")[..],
            b"el"
        );
        let listed: Vec<_> = store.list(None).collect().await;
        assert_eq!(listed.len(), 1);
        store.delete(&path).await.expect("delete");
        let gone = store.head(&path).await;
        assert_eq!(outcome(&gone), "not_found");
    }

    #[test]
    fn an_area_is_the_first_segment() {
        assert_eq!(area(&Path::from("registry/blobs/sha256/ab")), "registry");
        assert_eq!(area(&Path::default()), "root");
    }
}
