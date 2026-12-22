//! Outbound HTTP requests, traced and timed whichever client sends them.

use std::fmt::Display;
use std::future::Future;
use std::time::Instant;

use tracing::{Instrument as _, field};

/// `method` as metrics name it: anyone may make up a method, so an unusual one is `_OTHER`.
pub fn method_name(method: &http::Method) -> &'static str {
    match method.as_str() {
        "GET" => "GET",
        "POST" => "POST",
        "PUT" => "PUT",
        "PATCH" => "PATCH",
        "DELETE" => "DELETE",
        "HEAD" => "HEAD",
        "OPTIONS" => "OPTIONS",
        _ => "_OTHER",
    }
}

/// Who an outbound request goes to and how, as the span and the metric name it.
#[derive(Clone, Copy, Debug)]
pub struct HttpCall {
    /// The service called, such as `aws-sts`: never a host someone else chooses.
    pub service: &'static str,
    /// The request's method.
    pub method: &'static str,
}

impl HttpCall {
    /// A `method` request to `service`.
    pub fn new(service: &'static str, method: &http::Method) -> Self {
        Self {
            service,
            method: method_name(method),
        }
    }

    /// A `POST` to `service`.
    pub const fn post(service: &'static str) -> Self {
        Self {
            service,
            method: "POST",
        }
    }

    /// Waits for `request`'s response headers and records `tartan.http.client.duration`.
    /// `status` reads the status code from the response.
    pub async fn send<T, E: Display>(
        self,
        request: impl Future<Output = Result<T, E>>,
        status: impl FnOnce(&T) -> u16,
    ) -> Result<T, E> {
        let span = tracing::info_span!(
            "http.client",
            otel.name = %format_args!("{} {}", self.method, self.service),
            otel.kind = "client",
            service = self.service,
            http.request.method = self.method,
            http.response.status_code = field::Empty,
            otel.status_code = field::Empty,
        );
        let started = Instant::now();
        let result = request.instrument(span.clone()).await;
        let code = result.as_ref().ok().map(status);
        if let Some(code) = code {
            span.record("http.response.status_code", code);
        }
        if code.is_none_or(|code| code >= 400) {
            span.record("otel.status_code", "ERROR");
        }
        crate::metrics().record_http_client(self.service, self.method, code, started.elapsed());
        result
    }
}
