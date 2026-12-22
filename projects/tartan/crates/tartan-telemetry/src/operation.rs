//! Long operations and their steps, each timed as a span and a metric.
//!
//! An [`Operation`] is a piece of work someone may ask "why is this slow?" about, such as
//! registering an extension. Its [`step`]s are the parts that can each be the answer. The metric
//! names the operation and the step; what the work was about (a repository, a commit) belongs on
//! the span, where any number of values is fine.
//!
//! The timed work is boxed. Actors nest many steps in one future, and by value each layer holds
//! the ones inside it, until spawning the outermost overflows a worker thread's stack.

use std::fmt::Display;
use std::future::Future;
use std::time::Instant;

use opentelemetry::KeyValue;
use tracing::{Instrument as _, Span, field};

/// A named operation, timed from [`Operation::run`] until its future ends or is dropped.
#[derive(Debug)]
pub struct Operation {
    name: &'static str,
    span: Span,
    attributes: Vec<KeyValue>,
}

impl Operation {
    /// The operation `name`, traced by `span`. The span may declare `outcome` and
    /// `otel.status_code` as empty fields to have them filled in.
    pub fn new(name: &'static str, span: Span) -> Self {
        Self {
            name,
            span,
            attributes: Vec::new(),
        }
    }

    /// Adds an attribute to the metric. Its values must be few: an extension's id is fine, an
    /// installation's is not.
    #[must_use]
    pub fn with(mut self, key: &'static str, value: impl Into<String>) -> Self {
        self.attributes.push(KeyValue::new(key, value.into()));
        self
    }

    /// Runs `future` as this operation and records `tartan.operation.duration`.
    pub fn run<T, E: Display>(
        self,
        future: impl Future<Output = Result<T, E>>,
    ) -> impl Future<Output = Result<T, E>> {
        let future = Box::pin(future);
        self.time(future)
    }

    async fn time<T, E: Display>(self, future: impl Future<Output = Result<T, E>>) -> Result<T, E> {
        let mut timer = Timer::start(self.span.clone(), move |outcome, seconds| {
            let mut attributes = self.attributes;
            attributes.push(KeyValue::new("operation", self.name));
            attributes.push(KeyValue::new("outcome", outcome));
            crate::metrics()
                .operation_duration
                .record(seconds, &attributes);
        });
        let result = future.instrument(self.span).await;
        timer.finish(&result);
        result
    }
}

/// Runs `future` as the step `step` of `operation` and records
/// `tartan.operation.step.duration`.
pub fn step<T, E: Display>(
    operation: &'static str,
    step: &'static str,
    future: impl Future<Output = Result<T, E>>,
) -> impl Future<Output = Result<T, E>> {
    let future = Box::pin(future);
    async move {
        let span = step_span(operation, step);
        let mut timer = Timer::start(span.clone(), move |outcome, seconds| {
            record_step(operation, step, outcome, seconds);
        });
        let result = future.instrument(span).await;
        timer.finish(&result);
        result
    }
}

/// Like [`step`], for a future that cannot fail, such as waiting for a lock.
pub fn wait<T>(
    operation: &'static str,
    step: &'static str,
    future: impl Future<Output = T>,
) -> impl Future<Output = T> {
    let future = Box::pin(future);
    async move {
        let span = step_span(operation, step);
        let mut timer = Timer::start(span.clone(), move |outcome, seconds| {
            record_step(operation, step, outcome, seconds);
        });
        let value = future.instrument(span).await;
        timer.finish(&Ok::<_, std::convert::Infallible>(()));
        value
    }
}

fn step_span(operation: &'static str, step: &'static str) -> Span {
    tracing::info_span!(
        "operation.step",
        otel.name = %format_args!("{operation} {step}"),
        operation,
        step,
        outcome = field::Empty,
        error.message = field::Empty,
        otel.status_code = field::Empty,
    )
}

fn record_step(operation: &'static str, step: &'static str, outcome: &'static str, seconds: f64) {
    crate::metrics().operation_step_duration.record(
        seconds,
        &[
            KeyValue::new("operation", operation),
            KeyValue::new("step", step),
            KeyValue::new("outcome", outcome),
        ],
    );
}

/// Records once: when the work finishes, or as `cancelled` when it is dropped first. Work that a
/// caller gave up on is often the slowest, so it must not go missing.
struct Timer<F: FnOnce(&'static str, f64)> {
    started: Instant,
    span: Span,
    record: Option<F>,
}

impl<F: FnOnce(&'static str, f64)> Timer<F> {
    fn start(span: Span, record: F) -> Self {
        Self {
            started: Instant::now(),
            span,
            record: Some(record),
        }
    }

    fn finish<T, E: Display>(&mut self, result: &Result<T, E>) {
        match result {
            Ok(_) => self.record("ok"),
            Err(error) => {
                self.span
                    .record("error.message", field::display(format_args!("{error:#}")));
                self.span.record("otel.status_code", "ERROR");
                self.record("error");
            }
        }
    }

    fn record(&mut self, outcome: &'static str) {
        if let Some(record) = self.record.take() {
            self.span.record("outcome", outcome);
            record(outcome, self.started.elapsed().as_secs_f64());
        }
    }
}

impl<F: FnOnce(&'static str, f64)> Drop for Timer<F> {
    fn drop(&mut self) {
        self.record("cancelled");
    }
}
