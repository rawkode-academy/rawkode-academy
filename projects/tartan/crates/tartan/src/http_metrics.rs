//! Metrics for the requests the gateway answers.
//!
//! A request counts as active until its response body has been sent, so a clone that streams for
//! minutes shows as one. Its duration is the time to the response headers, which is what the
//! forge's own work decides; the body's is recorded apart, since a slow reader sets it.

use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Instant;

use axum::body::{Body, Bytes, HttpBody};
use axum::extract::{MatchedPath, Request};
use axum::http::{HeaderMap, header};
use axum::middleware::Next;
use axum::response::Response;
use http_body::{Frame, SizeHint};
use tartan_telemetry::KeyValue;

/// The status recorded for a request whose client left before the forge answered, as nginx has
/// it.
const CLIENT_CLOSED: u16 = 499;

/// The route a request matched, with its parameters unfilled: what spans and metrics name
/// requests by, since paths hold repository names.
pub(crate) fn route<B>(request: &axum::http::Request<B>) -> &str {
    if let Some(matched) = request.extensions().get::<MatchedPath>() {
        return matched.as_str();
    }
    let path = request.uri().path();
    if !crate::git_proxy::is_git_request(request.method(), request.uri()) {
        "web"
    } else if path.ends_with("/git-receive-pack") {
        "git-receive-pack"
    } else if path.ends_with("/git-upload-pack") {
        "git-upload-pack"
    } else {
        "git"
    }
}

/// Who sent a request, in the few values a metric can hold. The user agent itself is on the span.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Client {
    kind: &'static str,
    credentials: &'static str,
}

impl Client {
    fn of(headers: &HeaderMap) -> Self {
        let agent = user_agent(headers).to_ascii_lowercase();
        let is = |words: &[&str]| words.iter().any(|word| agent.contains(word));
        // Crawlers come first, because most say they are Mozilla too.
        let kind = if is(&["bot", "crawl", "spider", "slurp", "externalhit"]) {
            "crawler"
        } else if agent.starts_with("git/") {
            "git"
        } else if agent.starts_with("mozilla/") {
            "browser"
        } else {
            "other"
        };
        // What was presented, which may turn out to be expired or forged.
        let session = |value: &header::HeaderValue| {
            value
                .to_str()
                .is_ok_and(|cookies| cookies.contains("tartan_session="))
        };
        let credentials = if headers.contains_key(header::AUTHORIZATION) {
            "token"
        } else if headers.get_all(header::COOKIE).iter().any(session) {
            "session"
        } else {
            "none"
        };
        Self { kind, credentials }
    }
}

pub(crate) fn user_agent(headers: &HeaderMap) -> &str {
    headers
        .get(header::USER_AGENT)
        .and_then(|agent| agent.to_str().ok())
        .unwrap_or_default()
}

/// Records every request answered by `next`.
pub(crate) async fn record(request: Request, next: Next) -> Response {
    let mut exchange = Exchange::start(
        tartan_telemetry::method_name(request.method()),
        route(&request).to_owned(),
        Client::of(request.headers()),
    );
    let response = next.run(request).await;
    exchange.answered(response.status().as_u16());
    response.map(|body| Body::new(Counted { body, exchange }))
}

/// One request and its response, recorded when dropped: a client that gives up drops the request
/// before it is answered.
struct Exchange {
    attributes: [KeyValue; 2],
    client: Client,
    started: Instant,
    answered: Option<(u16, Instant)>,
    sent: u64,
}

impl Exchange {
    fn start(method: &'static str, route: String, client: Client) -> Self {
        let attributes = [
            KeyValue::new("http.request.method", method),
            KeyValue::new("http.route", route),
        ];
        tartan_telemetry::metrics()
            .http_server_active
            .add(1, &attributes);
        Self {
            attributes,
            client,
            started: Instant::now(),
            answered: None,
            sent: 0,
        }
    }

    fn answered(&mut self, status: u16) {
        self.answered = Some((status, Instant::now()));
        self.record_duration(status);
    }

    fn record_duration(&self, status: u16) {
        let [method, route, status] = self.with_status(status);
        tartan_telemetry::metrics().http_server_duration.record(
            self.started.elapsed().as_secs_f64(),
            &[
                method,
                route,
                status,
                KeyValue::new("tartan.client.kind", self.client.kind),
                KeyValue::new("tartan.client.credentials", self.client.credentials),
            ],
        );
    }

    fn with_status(&self, status: u16) -> [KeyValue; 3] {
        let [method, route] = self.attributes.clone();
        [
            method,
            route,
            KeyValue::new("http.response.status_code", i64::from(status)),
        ]
    }
}

impl Drop for Exchange {
    fn drop(&mut self) {
        let metrics = tartan_telemetry::metrics();
        metrics.http_server_active.add(-1, &self.attributes);
        match self.answered {
            Some((status, at)) => {
                let attributes = self.with_status(status);
                metrics
                    .http_server_body_duration
                    .record(at.elapsed().as_secs_f64(), &attributes);
                metrics.http_server_body_size.record(self.sent, &attributes);
            }
            None => self.record_duration(CLIENT_CLOSED),
        }
    }
}

/// A response body that counts what it sends and ends its [`Exchange`] with itself.
struct Counted {
    body: Body,
    exchange: Exchange,
}

impl HttpBody for Counted {
    type Data = Bytes;
    type Error = axum::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, axum::Error>>> {
        let frame = std::task::ready!(Pin::new(&mut self.body).poll_frame(cx));
        if let Some(Ok(frame)) = &frame
            && let Some(data) = frame.data_ref()
        {
            self.exchange.sent += data.len() as u64;
        }
        Poll::Ready(frame)
    }

    fn is_end_stream(&self) -> bool {
        self.body.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.body.size_hint()
    }
}

#[cfg(test)]
mod tests {
    use axum::Router;
    use axum::routing::get;
    use tower::ServiceExt as _;

    use super::*;

    async fn named(uri: &str) -> String {
        let app = Router::new()
            .nest(
                "/-/api",
                Router::new().route("/tree/{*path}", get(|| async { "" })),
            )
            .fallback(|| async { "" })
            .layer(axum::middleware::from_fn(
                |request: Request, next: Next| async move {
                    let name = route(&request).to_owned();
                    let mut response = next.run(request).await;
                    response
                        .headers_mut()
                        .insert("x-route", name.parse().expect("header"));
                    response
                },
            ));
        let request = Request::builder()
            .uri(uri)
            .body(Body::empty())
            .expect("request");
        let response = app.oneshot(request).await.expect("response");
        response.headers()["x-route"]
            .to_str()
            .expect("text")
            .to_owned()
    }

    #[tokio::test]
    async fn requests_are_named_by_route_and_never_by_path() {
        assert_eq!(named("/-/api/tree/acme/site").await, "/-/api/tree/{*path}");
        assert_eq!(named("/acme/site").await, "web");
        assert_eq!(
            named("/acme/site.git/git-upload-pack").await,
            "git-upload-pack"
        );
        assert_eq!(
            named("/acme/site.git/git-receive-pack").await,
            "git-receive-pack"
        );
        assert_eq!(named("/acme/site.git/info/refs").await, "git");
        let bare = "/acme/site/info/refs";
        assert_eq!(
            named(&format!("{bare}?service=git-upload-pack")).await,
            "git"
        );
        assert_eq!(named(bare).await, "web");
    }

    #[test]
    fn clients_are_told_apart_by_agent_and_credentials() {
        let client = |agent: &str, credential: Option<(header::HeaderName, &str)>| {
            let mut headers = HeaderMap::new();
            headers.insert(header::USER_AGENT, agent.parse().expect("agent"));
            if let Some((name, value)) = credential {
                headers.insert(name, value.parse().expect("credential"));
            }
            let Client { kind, credentials } = Client::of(&headers);
            (kind, credentials)
        };
        let crawler = "Mozilla/5.0 (compatible; Googlebot/2.1; +http://www.google.com/bot.html)";
        let browser = "Mozilla/5.0 (X11; Linux x86_64) Firefox/140.0";
        let cookie = (header::COOKIE, "a=b; __Host-tartan_session=secret");
        assert_eq!(client(crawler, None), ("crawler", "none"));
        assert_eq!(client(browser, None), ("browser", "none"));
        assert_eq!(client(browser, Some(cookie)), ("browser", "session"));
        let token = (header::AUTHORIZATION, "Bearer secret");
        assert_eq!(client("git/2.52.0", Some(token)), ("git", "token"));
        assert_eq!(client("", None), ("other", "none"));
    }

    #[tokio::test]
    async fn counting_a_body_keeps_its_contents_and_length() {
        let counted = Body::new(Counted {
            body: Body::from("hello"),
            exchange: Exchange::start("GET", "web".to_owned(), Client::of(&HeaderMap::new())),
        });
        assert_eq!(counted.size_hint().exact(), Some(5));
        let bytes = axum::body::to_bytes(counted, 16).await.expect("body");
        assert_eq!(&bytes[..], b"hello");
    }
}
