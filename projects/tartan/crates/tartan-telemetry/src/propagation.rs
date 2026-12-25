//! W3C Trace Context (`traceparent` / `tracestate`) and Baggage propagation helpers for HTTP
//! boundaries, actor envelopes, CI launch specifications, and spawned Tokio tasks.
//!
//! HTTP helpers extract and inject an OpenTelemetry [`Context`]. Task helpers
//! capture [`tracing::Span::current()`] before spawning work.
//!
//! [`Context`]: https://docs.rs/opentelemetry/0.28.0/opentelemetry/struct.Context.html
//! [`tracing::Span::current()`]: https://docs.rs/tracing/0.1.44/tracing/struct.Span.html#method.current

use std::collections::HashMap;
use std::future::Future;

use opentelemetry::propagation::TextMapPropagator as _;
use opentelemetry::trace::TraceContextExt as _;
use opentelemetry::{Context, global};
use opentelemetry_http::{HeaderExtractor, HeaderInjector};
use opentelemetry_sdk::propagation::TraceContextPropagator;
use tracing::{Instrument as _, Span};
use tracing_opentelemetry::OpenTelemetrySpanExt as _;

/// Standard W3C Trace Context `traceparent` header name.
pub const TRACEPARENT_HEADER: &str = "traceparent";
/// Standard W3C Trace Context `tracestate` header name.
pub const TRACESTATE_HEADER: &str = "tracestate";

/// Extracts trace context from incoming HTTP headers using the global propagator.
/// Falls back to W3C `TraceContextPropagator` if the extracted span context is invalid.
pub fn extract_http_context(headers: &http::HeaderMap) -> Context {
    let cx =
        global::get_text_map_propagator(|propagator| propagator.extract(&HeaderExtractor(headers)));
    if cx.span().span_context().is_valid() {
        return cx;
    }
    TraceContextPropagator::new().extract(&HeaderExtractor(headers))
}

/// Injects the current span's OpenTelemetry context into outgoing HTTP headers.
///
/// Works with both Axum and `reqwest` `HeaderMap`s.
pub fn inject_http_context(headers: &mut http::HeaderMap) {
    let cx = Span::current().context();
    inject_context_into_headers(&cx, headers);
}

/// Injects the supplied OpenTelemetry context into outgoing HTTP headers.
pub fn inject_context_into_headers(cx: &Context, headers: &mut http::HeaderMap) {
    if !cx.span().span_context().is_valid() {
        return;
    }
    global::get_text_map_propagator(|propagator| {
        propagator.inject_context(cx, &mut HeaderInjector(headers));
    });
    if !headers.contains_key(TRACEPARENT_HEADER) {
        TraceContextPropagator::new().inject_context(cx, &mut HeaderInjector(headers));
    }
}

/// Attaches the W3C trace context carried in `headers` as the parent of `span`, if valid.
pub fn set_parent_from_http_headers(span: &Span, headers: &http::HeaderMap) {
    let parent = extract_http_context(headers);
    if parent.span().span_context().is_valid() {
        span.set_parent(parent);
    }
}

/// Serializes the active span's W3C `traceparent` and `tracestate` values, if a valid trace
/// context is active.
pub fn current_trace_headers() -> (Option<String>, Option<String>) {
    let cx = Span::current().context();
    if !cx.span().span_context().is_valid() {
        return (None, None);
    }
    let mut carrier: HashMap<String, String> = HashMap::new();
    global::get_text_map_propagator(|propagator| {
        propagator.inject_context(&cx, &mut carrier);
    });
    if !carrier.contains_key(TRACEPARENT_HEADER) {
        TraceContextPropagator::new().inject_context(&cx, &mut carrier);
    }
    (
        carrier.remove(TRACEPARENT_HEADER),
        carrier.remove(TRACESTATE_HEADER),
    )
}

/// Returns the active span's W3C `traceparent` string, if a valid trace context is active.
pub fn current_traceparent() -> Option<String> {
    current_trace_headers().0
}

/// Returns the active span's W3C `tracestate` string, if present.
pub fn current_tracestate() -> Option<String> {
    current_trace_headers().1
}

/// Extracts trace context from `traceparent` and an optional `tracestate`.
pub fn context_from_traceparent(traceparent: &str, tracestate: Option<&str>) -> Context {
    let mut carrier: HashMap<String, String> = HashMap::with_capacity(2);
    carrier.insert(TRACEPARENT_HEADER.to_owned(), traceparent.to_owned());
    if let Some(state) = tracestate
        && !state.trim().is_empty()
    {
        carrier.insert(TRACESTATE_HEADER.to_owned(), state.to_owned());
    }
    let cx = global::get_text_map_propagator(|propagator| propagator.extract(&carrier));
    if cx.span().span_context().is_valid() {
        return cx;
    }
    TraceContextPropagator::new().extract(&carrier)
}

/// Sets `span`'s parent context from an optional W3C `traceparent` (and optional `tracestate`).
///
/// Silently ignores `None` or invalid traceparent strings so malformed callers never disrupt
/// request processing.
pub fn set_parent_from_traceparent(
    span: &Span,
    traceparent: Option<&str>,
    tracestate: Option<&str>,
) {
    let Some(tp) = traceparent.map(str::trim).filter(|s| !s.is_empty()) else {
        return;
    };
    let parent = context_from_traceparent(tp, tracestate);
    if parent.span().span_context().is_valid() {
        span.set_parent(parent);
    }
}

/// Returns `true` if `value` is a valid W3C Trace Context `traceparent` string
/// (`00-<32 hex trace-id>-<16 hex span-id>-<2 hex flags>` with non-zero trace and span IDs).
pub fn is_valid_traceparent(value: &str) -> bool {
    context_from_traceparent(value.trim(), None)
        .span()
        .span_context()
        .is_valid()
}

/// Spawns a Tokio task with the current tracing span and dispatcher.
pub fn spawn_instrumented<F>(future: F) -> tokio::task::JoinHandle<F::Output>
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    use tracing::instrument::WithSubscriber as _;
    let span = Span::current();
    let dispatch = tracing::dispatcher::get_default(Clone::clone);
    tokio::spawn(future.instrument(span).with_subscriber(dispatch))
}

/// Runs `f` in a blocking Tokio task with the current tracing span and dispatcher.
pub fn spawn_blocking_instrumented<F, R>(f: F) -> tokio::task::JoinHandle<R>
where
    F: FnOnce() -> R + Send + 'static,
    R: Send + 'static,
{
    let span = Span::current();
    let dispatch = tracing::dispatcher::get_default(Clone::clone);
    let queued = std::time::Instant::now();
    tokio::task::spawn_blocking(move || {
        crate::metrics()
            .blocking_wait
            .record(queued.elapsed().as_secs_f64(), &[]);
        tracing::dispatcher::with_default(&dispatch, || span.in_scope(f))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use opentelemetry::trace::{SpanContext, SpanId, TraceFlags, TraceId, TraceState};
    use opentelemetry_sdk::trace::SdkTracerProvider;
    use tracing_subscriber::layer::SubscriberExt as _;

    #[test]
    fn http_header_round_trip_preserves_trace_and_span_ids() {
        crate::init_propagator();
        let trace_id = TraceId::from_hex("4bf92f3577b34da6a3ce929d0e0e4736").expect("trace id");
        let span_id = SpanId::from_hex("00f067aa0ba902b7").expect("span id");
        let trace_state = TraceState::from_key_value([("tartan", "1")]).expect("tracestate");
        let sc = SpanContext::new(trace_id, span_id, TraceFlags::SAMPLED, true, trace_state);
        let original = Context::new().with_remote_span_context(sc);

        let mut headers = http::HeaderMap::new();
        inject_context_into_headers(&original, &mut headers);

        let tp = headers
            .get(TRACEPARENT_HEADER)
            .and_then(|v| v.to_str().ok())
            .expect("traceparent header injected");
        assert_eq!(
            tp,
            "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01"
        );
        assert_eq!(
            headers.get(TRACESTATE_HEADER).and_then(|v| v.to_str().ok()),
            Some("tartan=1")
        );

        let extracted = extract_http_context(&headers);
        let extracted_span = extracted.span();
        let extracted_sc = extracted_span.span_context();
        assert!(extracted_sc.is_valid());
        assert_eq!(extracted_sc.trace_id(), trace_id);
        assert_eq!(extracted_sc.span_id(), span_id);
        assert_eq!(extracted_sc.trace_state().get("tartan"), Some("1"));
    }

    #[test]
    fn traceparent_validation_and_span_parenting() {
        crate::init_propagator();
        let valid_tp = "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01";
        assert!(is_valid_traceparent(valid_tp));
        assert!(!is_valid_traceparent("not-a-traceparent"));
        assert!(!is_valid_traceparent(
            "00-00000000000000000000000000000000-00f067aa0ba902b7-01"
        ));

        let provider = SdkTracerProvider::builder().build();
        let tracer = opentelemetry::trace::TracerProvider::tracer(&provider, "test-propagation");
        let subscriber =
            tracing_subscriber::registry().with(tracing_opentelemetry::layer().with_tracer(tracer));

        tracing::subscriber::with_default(subscriber, || {
            let span = tracing::info_span!("child_op");
            set_parent_from_traceparent(&span, Some(valid_tp), Some("vendor=abc"));
            let _enter = span.enter();

            let (tp, ts) = current_trace_headers();
            let tp = tp.expect("active span should yield traceparent");
            assert!(
                tp.starts_with("00-4bf92f3577b34da6a3ce929d0e0e4736-"),
                "child span must inherit parent trace id: {tp}"
            );
            assert_ne!(
                tp, valid_tp,
                "child span should have its own span id, not reuse parent span id"
            );
            assert_eq!(ts.as_deref(), Some("vendor=abc"));
        });
    }

    #[tokio::test]
    async fn spawn_instrumented_preserves_trace_context() {
        crate::init_propagator();
        let provider = SdkTracerProvider::builder().build();
        let tracer = opentelemetry::trace::TracerProvider::tracer(&provider, "test-spawn");
        let subscriber =
            tracing_subscriber::registry().with(tracing_opentelemetry::layer().with_tracer(tracer));
        let dispatch = tracing::Dispatch::new(subscriber);

        let valid_tp = "00-11111111111111111111111111111111-2222222222222222-01";
        let result = tracing::dispatcher::with_default(&dispatch, || {
            let parent = tracing::info_span!("parent_task");
            set_parent_from_traceparent(&parent, Some(valid_tp), None);
            let _enter = parent.enter();

            let async_handle = spawn_instrumented(async move { current_traceparent() });
            let blocking_handle = spawn_blocking_instrumented(current_traceparent);
            (async_handle, blocking_handle)
        });

        let async_tp = result.0.await.expect("async task").expect("async tp");
        let blocking_tp = result.1.await.expect("blocking task").expect("blocking tp");
        assert!(async_tp.starts_with("00-11111111111111111111111111111111-"));
        assert!(blocking_tp.starts_with("00-11111111111111111111111111111111-"));
    }
}
