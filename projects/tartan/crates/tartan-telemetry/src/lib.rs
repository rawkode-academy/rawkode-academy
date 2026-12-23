//! Shared OpenTelemetry tracing, metrics, structured logging, and W3C trace context propagation
//! for every Tartan binary and crate.
//!
//! Call [`init`] once at process startup (with a [`TelemetryConfig`]) and keep the returned
//! [`TelemetryGuard`] alive until shutdown, calling [`TelemetryGuard::shutdown`] before exit so
//! buffered spans and metrics flush cleanly.
//!
//! When `OTEL_EXPORTER_OTLP_ENDPOINT` (or a signal-specific endpoint) is unset, [`init`] installs
//! in-process SDK providers with no network exporters so local development and unit tests generate
//! valid W3C trace/span IDs without a collector and never panic.

mod export;
pub mod http_client;
pub mod metrics;
pub mod operation;
pub mod process;
pub mod propagation;

use std::io::Write as _;
use std::sync::OnceLock;

use anyhow::{Context as _, Result};
use opentelemetry::global;
use opentelemetry::propagation::TextMapCompositePropagator;
use opentelemetry::trace::TracerProvider as _;
use opentelemetry_otlp::{
    MetricExporter, Protocol, SpanExporter, WithExportConfig as _, WithHttpConfig as _,
};
use opentelemetry_sdk::Resource;
use opentelemetry_sdk::metrics::{PeriodicReader, SdkMeterProvider, Temporality};
use opentelemetry_sdk::propagation::{BaggagePropagator, TraceContextPropagator};
use opentelemetry_sdk::trace::SdkTracerProvider;
use opentelemetry_semantic_conventions::resource::{SERVICE_NAME, SERVICE_VERSION};
use tracing_subscriber::layer::SubscriberExt as _;
use tracing_subscriber::util::SubscriberInitExt as _;
use tracing_subscriber::{EnvFilter, Layer, fmt};

pub use opentelemetry::KeyValue;

pub use crate::export::set_bearer_token;
pub use crate::http_client::{HttpCall, method_name};
pub use crate::metrics::{TartanMetrics, metrics};
pub use crate::operation::{Operation, step, wait};
pub use crate::process::observe_process;
pub use crate::propagation::{
    TRACEPARENT_HEADER, TRACESTATE_HEADER, context_from_traceparent, current_trace_headers,
    current_traceparent, current_tracestate, extract_http_context, inject_context_into_headers,
    inject_http_context, is_valid_traceparent, set_parent_from_http_headers,
    set_parent_from_traceparent, spawn_blocking_instrumented, spawn_instrumented,
};

/// Structured log output format selected via `TARTAN_LOG_FORMAT`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LogFormat {
    /// Human-readable logs on stderr (default).
    #[default]
    Pretty,
    /// Single-line JSON logs on stderr, suitable for log aggregators.
    Json,
}

impl LogFormat {
    /// Parses `TARTAN_LOG_FORMAT` (`"json"` or `"pretty"`), defaulting to [`LogFormat::Pretty`].
    pub fn from_env() -> Self {
        match std::env::var("TARTAN_LOG_FORMAT")
            .ok()
            .as_deref()
            .map(str::trim)
        {
            Some(value) if value.eq_ignore_ascii_case("json") => Self::Json,
            _ => Self::Pretty,
        }
    }
}

/// Transport protocol for OTLP export, selected via `OTEL_EXPORTER_OTLP_PROTOCOL`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OtlpProtocol {
    /// OTLP over HTTP/protobuf (default per OTel specification).
    #[default]
    HttpProtobuf,
    /// OTLP over HTTP/JSON.
    HttpJson,
    /// OTLP over gRPC (tonic).
    Grpc,
}

impl OtlpProtocol {
    /// Parses `OTEL_EXPORTER_OTLP_PROTOCOL`, defaulting to [`OtlpProtocol::HttpProtobuf`].
    pub fn from_env() -> Self {
        match std::env::var("OTEL_EXPORTER_OTLP_PROTOCOL")
            .ok()
            .as_deref()
            .map(str::trim)
        {
            Some(value) if value.eq_ignore_ascii_case("grpc") => Self::Grpc,
            Some(value) if value.eq_ignore_ascii_case("http/json") => Self::HttpJson,
            _ => Self::HttpProtobuf,
        }
    }
}

/// Configuration for [`init`].
#[derive(Clone, Debug)]
pub struct TelemetryConfig {
    /// OpenTelemetry `service.name` resource attribute (overridden by `OTEL_SERVICE_NAME` when
    /// constructed with [`TelemetryConfig::from_env`]).
    pub service_name: String,
    /// OpenTelemetry `service.version` resource attribute.
    pub service_version: String,
    /// Optional OTLP collector endpoint. When `None` (and signal-specific env vars are unset),
    /// in-process no-export providers are installed.
    pub otlp_endpoint: Option<String>,
    /// OTLP protocol (`http/protobuf`, `http/json` or `grpc`).
    pub otlp_protocol: OtlpProtocol,
    /// Structured log format (`pretty` or `json`).
    pub log_format: LogFormat,
    /// Optional explicit `EnvFilter` directive string; when `None`, falls back to `RUST_LOG` or
    /// `default_filter`.
    pub env_filter: Option<String>,
    /// Fallback `EnvFilter` directive when neither `env_filter` nor `RUST_LOG` is set.
    pub default_filter: String,
    /// Whether to install the formatted stderr log layer alongside the OpenTelemetry layer.
    ///
    /// CLI commands that need silent stderr unless explicitly requested can set this to `false`
    /// while still exporting OTLP traces.
    pub emit_stderr_logs: bool,
}

impl TelemetryConfig {
    /// Builds a configuration from standard OpenTelemetry and Tartan environment variables, using
    /// `default_service_name` when `OTEL_SERVICE_NAME` is unset.
    pub fn from_env(default_service_name: impl Into<String>) -> Self {
        let service_name =
            non_empty_env("OTEL_SERVICE_NAME").unwrap_or_else(|| default_service_name.into());
        Self {
            service_name,
            service_version: env!("CARGO_PKG_VERSION").to_owned(),
            otlp_endpoint: non_empty_env("OTEL_EXPORTER_OTLP_ENDPOINT"),
            otlp_protocol: OtlpProtocol::from_env(),
            log_format: LogFormat::from_env(),
            env_filter: None,
            default_filter: "info".to_owned(),
            emit_stderr_logs: true,
        }
    }

    /// Sets the `service.version` resource attribute.
    pub fn with_service_version(mut self, version: impl Into<String>) -> Self {
        self.service_version = version.into();
        self
    }

    /// Sets an explicit `EnvFilter` directive string (e.g. from `TT_LOG`).
    pub fn with_env_filter(mut self, filter: impl Into<String>) -> Self {
        self.env_filter = Some(filter.into());
        self
    }

    /// Controls whether formatted logs are written to `stderr`.
    pub fn with_stderr_logs(mut self, enabled: bool) -> Self {
        self.emit_stderr_logs = enabled;
        self
    }

    /// Sets the fallback `EnvFilter` directive used when `RUST_LOG` is unset.
    pub fn with_default_filter(mut self, filter: impl Into<String>) -> Self {
        self.default_filter = filter.into();
        self
    }

    fn traces_otlp_enabled(&self) -> bool {
        self.otlp_endpoint.is_some()
            || non_empty_env("OTEL_EXPORTER_OTLP_TRACES_ENDPOINT").is_some()
    }

    fn metrics_otlp_enabled(&self) -> bool {
        self.otlp_endpoint.is_some()
            || non_empty_env("OTEL_EXPORTER_OTLP_METRICS_ENDPOINT").is_some()
    }
}

/// Lifetime guard returned by [`init`]. Flushes and shuts down OpenTelemetry trace and metric
/// providers when [`TelemetryGuard::shutdown`] is called or when the guard is dropped.
pub struct TelemetryGuard {
    tracer_provider: Option<SdkTracerProvider>,
    meter_provider: Option<SdkMeterProvider>,
}

impl std::fmt::Debug for TelemetryGuard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TelemetryGuard")
            .field("tracer_active", &self.tracer_provider.is_some())
            .field("meter_active", &self.meter_provider.is_some())
            .finish()
    }
}

impl TelemetryGuard {
    /// Flushes buffered spans and metrics and shuts down the underlying SDK providers.
    ///
    /// Calling `shutdown` more than once is a safe no-op.
    pub fn shutdown(&mut self) {
        if let Some(provider) = self.tracer_provider.take() {
            let _ = provider.force_flush();
            let _ = provider.shutdown();
        }
        if let Some(provider) = self.meter_provider.take() {
            let _ = provider.force_flush();
            let _ = provider.shutdown();
        }
    }
}

impl Drop for TelemetryGuard {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Ensures the global W3C `TraceContextPropagator` + `BaggagePropagator` composite propagator is
/// installed. Safe to call multiple times (idempotent).
pub fn init_propagator() {
    static INIT: OnceLock<()> = OnceLock::new();
    INIT.get_or_init(|| {
        global::set_text_map_propagator(TextMapCompositePropagator::new(vec![
            Box::new(TraceContextPropagator::new()),
            Box::new(BaggagePropagator::new()),
        ]));
    });
}

/// Initializes OpenTelemetry tracing, metrics, W3C propagation, and the `tracing-subscriber`
/// pipeline according to `config`.
///
/// Logs are always written to `stderr` (never `stdout`) when enabled, preserving clean `stdout`
/// streams for CLI tools and structured protocol payloads.
pub fn init(config: TelemetryConfig) -> Result<TelemetryGuard> {
    init_propagator();

    let resource = Resource::builder()
        .with_attributes([
            KeyValue::new(SERVICE_NAME, config.service_name.clone()),
            KeyValue::new(SERVICE_VERSION, config.service_version.clone()),
        ])
        .build();

    let tracer_provider = build_tracer_provider(&config, resource.clone())?;
    global::set_tracer_provider(tracer_provider.clone());
    let tracer = tracer_provider.tracer(config.service_name.clone());

    let meter_provider = build_meter_provider(&config, resource)?;
    global::set_meter_provider(meter_provider.clone());
    crate::metrics::refresh_global_metrics();

    let filter = build_env_filter(&config);
    let otel_layer = tracing_opentelemetry::layer()
        .with_location(false)
        .with_threads(false)
        .with_tracer(tracer);

    let fmt_layer = if config.emit_stderr_logs {
        match config.log_format {
            LogFormat::Json => Some(
                fmt::layer()
                    .json()
                    .with_current_span(true)
                    .with_span_list(true)
                    .with_writer(std::io::stderr)
                    .boxed(),
            ),
            LogFormat::Pretty => Some(fmt::layer().with_writer(std::io::stderr).boxed()),
        }
    } else {
        None
    };

    // Use `try_init` so callers (or tests) never panic if another subscriber was already set.
    let _ = tracing_subscriber::registry()
        .with(filter)
        .with(otel_layer)
        .with(fmt_layer)
        .try_init();

    // Flush stderr buffer if anything was emitted during init.
    let _ = std::io::stderr().flush();

    Ok(TelemetryGuard {
        tracer_provider: Some(tracer_provider),
        meter_provider: Some(meter_provider),
    })
}

fn build_env_filter(config: &TelemetryConfig) -> EnvFilter {
    if let Some(directive) = &config.env_filter
        && let Ok(parsed) = EnvFilter::try_new(directive)
    {
        return parsed;
    }
    EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new(config.default_filter.as_str()))
}

fn build_tracer_provider(
    config: &TelemetryConfig,
    resource: Resource,
) -> Result<SdkTracerProvider> {
    let mut builder = SdkTracerProvider::builder().with_resource(resource);
    if config.traces_otlp_enabled() {
        let exporter = match config.otlp_protocol {
            OtlpProtocol::Grpc => {
                let mut exp = SpanExporter::builder().with_tonic();
                if let Some(endpoint) = &config.otlp_endpoint {
                    exp = exp.with_endpoint(endpoint.clone());
                }
                exp.build().context("build OTLP gRPC span exporter")?
            }
            OtlpProtocol::HttpProtobuf | OtlpProtocol::HttpJson => {
                let mut exp = SpanExporter::builder()
                    .with_http()
                    .with_http_client(export::client(gzip_from_env(), export::TIMEOUT)?)
                    .with_protocol(http_protocol(config.otlp_protocol));
                if let Some(endpoint) = &config.otlp_endpoint {
                    exp = exp.with_endpoint(endpoint.clone());
                }
                exp.build().context("build OTLP HTTP span exporter")?
            }
        };
        builder = builder.with_batch_exporter(exporter);
    }
    Ok(builder.build())
}

fn build_meter_provider(config: &TelemetryConfig, resource: Resource) -> Result<SdkMeterProvider> {
    let mut builder = SdkMeterProvider::builder().with_resource(resource);
    if config.metrics_otlp_enabled() {
        let exporter = match config.otlp_protocol {
            OtlpProtocol::Grpc => {
                let mut exp = MetricExporter::builder()
                    .with_tonic()
                    .with_temporality(temporality_from_env());
                if let Some(endpoint) = &config.otlp_endpoint {
                    exp = exp.with_endpoint(endpoint.clone());
                }
                exp.build().context("build OTLP gRPC metric exporter")?
            }
            OtlpProtocol::HttpProtobuf | OtlpProtocol::HttpJson => {
                let mut exp = MetricExporter::builder()
                    .with_http()
                    .with_http_client(export::client(gzip_from_env(), export::TIMEOUT)?)
                    .with_protocol(http_protocol(config.otlp_protocol))
                    .with_temporality(temporality_from_env());
                if let Some(endpoint) = &config.otlp_endpoint {
                    exp = exp.with_endpoint(endpoint.clone());
                }
                exp.build().context("build OTLP HTTP metric exporter")?
            }
        };
        let reader = PeriodicReader::builder(exporter).build();
        builder = builder.with_reader(reader);
    }
    Ok(builder.build())
}

fn http_protocol(protocol: OtlpProtocol) -> Protocol {
    match protocol {
        OtlpProtocol::HttpJson => Protocol::HttpJson,
        OtlpProtocol::HttpProtobuf | OtlpProtocol::Grpc => Protocol::HttpBinary,
    }
}

/// `OTEL_EXPORTER_OTLP_METRICS_TEMPORALITY_PREFERENCE`, which this SDK version does not read.
fn temporality_from_env() -> Temporality {
    match non_empty_env("OTEL_EXPORTER_OTLP_METRICS_TEMPORALITY_PREFERENCE") {
        Some(value) if value.eq_ignore_ascii_case("delta") => Temporality::Delta,
        Some(value) if value.eq_ignore_ascii_case("lowmemory") => Temporality::LowMemory,
        _ => Temporality::Cumulative,
    }
}

/// `OTEL_EXPORTER_OTLP_COMPRESSION`, which this SDK version reads for gRPC alone.
fn gzip_from_env() -> bool {
    non_empty_env("OTEL_EXPORTER_OTLP_COMPRESSION")
        .is_some_and(|value| value.eq_ignore_ascii_case("gzip"))
}

fn non_empty_env(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn noop_init_and_shutdown_succeed_without_collector() {
        for format in [LogFormat::Pretty, LogFormat::Json] {
            let mut config = TelemetryConfig::from_env("tartan-test");
            config.otlp_endpoint = None;
            config.log_format = format;
            config.emit_stderr_logs = false;
            let mut guard = init(config).expect("telemetry init without collector");
            let _m = metrics();
            guard.shutdown();
            // Idempotent second shutdown.
            guard.shutdown();
        }
    }
}
