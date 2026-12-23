//! The HTTP client OTLP is exported with. It adds what the exporter lacks: a short-lived bearer
//! token that changes while the process runs ([`set_bearer_token`]), and gzip
//! (`OTEL_EXPORTER_OTLP_COMPRESSION=gzip`).

use std::io::Write as _;
use std::sync::{Arc, PoisonError, RwLock};
use std::time::Duration;

use anyhow::{Context as _, Result, anyhow};
use flate2::Compression;
use flate2::write::GzEncoder;
use http::header::{AUTHORIZATION, CONTENT_ENCODING, HeaderValue};
use http::uri::Scheme;
use opentelemetry_http::{Bytes, HttpClient, HttpError, Request, Response};

/// How long one export may take.
pub(crate) const TIMEOUT: Duration = Duration::from_secs(10);

static BEARER: RwLock<Option<HeaderValue>> = RwLock::new(None);

/// Sets the token metrics and traces are exported with from now on, over `https` only. Call it
/// again before the token expires.
pub fn set_bearer_token(token: &str) -> Result<()> {
    let mut value = HeaderValue::from_str(&format!("Bearer {token}"))
        .map_err(|_| anyhow!("the telemetry token is not a header value"))?;
    value.set_sensitive(true);
    *BEARER.write().unwrap_or_else(PoisonError::into_inner) = Some(value);
    Ok(())
}

#[derive(Debug)]
struct ExportClient {
    inner: Arc<dyn HttpClient>,
    gzip: bool,
}

/// The client for one exporter. It blocks, as the SDK's own export threads expect.
pub(crate) fn client(gzip: bool, timeout: Duration) -> Result<impl HttpClient + 'static> {
    // A blocking client cannot be made on a thread that runs async code.
    let inner = std::thread::spawn(move || {
        reqwest::blocking::Client::builder()
            .timeout(timeout)
            // A timed-out request closes an HTTP/1.1 connection, and the next one opens another.
            // HTTP/2 would keep using a dead one until the kernel gives up on it, 15 minutes later.
            .http1_only()
            .build()
    })
    .join()
    .map_err(|_| anyhow!("the OTLP HTTP client's thread panicked"))?
    .context("build the OTLP HTTP client")?;
    Ok(ExportClient {
        inner: Arc::new(inner),
        gzip,
    })
}

#[async_trait::async_trait]
impl HttpClient for ExportClient {
    async fn send_bytes(&self, request: Request<Bytes>) -> Result<Response<Bytes>, HttpError> {
        let bearer = BEARER
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        self.inner
            .send_bytes(prepare(request, bearer, self.gzip)?)
            .await
    }
}

fn prepare(
    mut request: Request<Bytes>,
    bearer: Option<HeaderValue>,
    gzip: bool,
) -> Result<Request<Bytes>, HttpError> {
    if let Some(bearer) = bearer
        && request.uri().scheme() == Some(&Scheme::HTTPS)
    {
        request.headers_mut().insert(AUTHORIZATION, bearer);
    }
    if gzip {
        let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
        encoder.write_all(request.body())?;
        *request.body_mut() = encoder.finish()?.into();
        request
            .headers_mut()
            .insert(CONTENT_ENCODING, HeaderValue::from_static("gzip"));
    }
    Ok(request)
}

#[cfg(test)]
mod tests {
    use std::io::Read as _;

    use super::*;

    fn request(uri: &str) -> Request<Bytes> {
        Request::post(uri)
            .body(Bytes::from_static(b"{}"))
            .expect("request")
    }

    #[test]
    fn sends_the_token_over_https_only() {
        let bearer = || Some(HeaderValue::from_static("Bearer t"));
        let sent = |uri: &str| {
            prepare(request(uri), bearer(), false)
                .expect("prepared")
                .headers()
                .contains_key(AUTHORIZATION)
        };
        assert!(sent("https://telemetry.example.com/v1/metrics"));
        assert!(!sent("http://collector:4318/v1/metrics"));
    }

    #[test]
    fn a_dead_connection_is_replaced_after_one_timeout() {
        use std::io::{BufRead as _, BufReader};
        use std::net::TcpListener;
        use std::task::{Context, Poll, Waker};

        let listener = TcpListener::bind("127.0.0.1:0").expect("listen");
        let uri = format!("http://{}/", listener.local_addr().expect("address"));
        let server = std::thread::spawn(move || {
            // The first connection never answers; the second does.
            let (silent, _) = listener.accept().expect("first connection");
            let (mut answering, _) = listener.accept().expect("second connection");
            let mut lines = BufReader::new(answering.try_clone().expect("clone")).lines();
            while lines
                .next()
                .is_some_and(|line| line.is_ok_and(|line| !line.is_empty()))
            {}
            answering
                .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n")
                .expect("answer");
            silent
        });
        let client = client(false, Duration::from_millis(200)).expect("client");
        // The client blocks, so its future is ready the first time it is polled.
        let send = || match std::pin::pin!(client.send_bytes(request(&uri)))
            .poll(&mut Context::from_waker(Waker::noop()))
        {
            Poll::Ready(result) => result,
            Poll::Pending => panic!("the client did not block"),
        };
        assert!(send().is_err());
        assert_eq!(send().expect("answered").status(), 200);
        server.join().expect("server");
    }

    #[test]
    fn compresses_the_body_when_asked() {
        let prepared = prepare(request("http://collector/v1/traces"), None, true).expect("gzip");
        assert_eq!(prepared.headers()[CONTENT_ENCODING], "gzip");
        let mut body = String::new();
        flate2::read::GzDecoder::new(prepared.body().as_ref())
            .read_to_string(&mut body)
            .expect("gunzip");
        assert_eq!(body, "{}");
    }
}
