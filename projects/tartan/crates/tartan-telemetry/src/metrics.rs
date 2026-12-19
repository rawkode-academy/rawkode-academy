//! Core OpenTelemetry metric instruments shared across the Tartan stack.

use std::sync::{Arc, RwLock};
use std::time::Duration;

use opentelemetry::metrics::{Counter, Histogram, Meter};
use opentelemetry::{KeyValue, global};

/// Core OpenTelemetry metrics for Tartan's actors, outbox, extensions, CI runner, and HTTP clients.
#[derive(Clone, Debug)]
pub struct TartanMetrics {
    /// Duration of Rivet actor RPC handlers in seconds (`tartan.actor.rpc.duration`).
    pub actor_rpc_duration: Histogram<f64>,
    /// Total Rivet actor RPC errors (`tartan.actor.rpc.errors`).
    pub actor_rpc_errors: Counter<u64>,
    /// Event outbox delivery lag in seconds (`tartan.outbox.delivery.lag`).
    pub outbox_delivery_lag: Histogram<f64>,
    /// Total event outbox delivery retries (`tartan.outbox.retries`).
    pub outbox_retries: Counter<u64>,
    /// WebAssembly extension call duration in seconds (`tartan.extension.call.duration`).
    pub extension_call_duration: Histogram<f64>,
    /// WebAssembly fuel consumed per extension call (`tartan.extension.fuel.consumed`).
    pub extension_fuel_consumed: Histogram<u64>,
    /// CI attempt wall-clock duration in seconds (`tartan.ci.attempt.duration`).
    pub ci_attempt_duration: Histogram<f64>,
    /// CI attempt terminal outcomes (`tartan.ci.attempt.outcomes`).
    pub ci_attempt_outcomes: Counter<u64>,
    /// Outbound HTTP client request duration in seconds (`tartan.http.client.duration`).
    pub http_client_duration: Histogram<f64>,
    /// Jetstream events processed (`tartan.jetstream.events`).
    pub jetstream_events: Counter<u64>,
    /// CI orphan sweeper reaped instances (`tartan.ci.sweeper.reaped`).
    pub ci_sweeper_reaped: Counter<u64>,
    /// Identity authentication attempts (`tartan.identity.auth`).
    pub identity_auth: Counter<u64>,
    /// Proof-reuse cache lookups and evictions (`tartan.proof_cache.requests`).
    pub proof_cache_requests: Counter<u64>,
    /// Git object cache operations (`tartan.git_cache.ops`).
    pub git_cache_ops: Counter<u64>,
    /// Git object cache operation duration in seconds (`tartan.git_cache.duration`).
    pub git_cache_duration: Histogram<f64>,
    /// SQLite transaction duration in seconds (`tartan.sqlite.tx.duration`).
    pub sqlite_tx_duration: Histogram<f64>,
    /// MCP JSON-RPC requests (`tartan.mcp.requests`).
    pub mcp_requests: Counter<u64>,
    /// MCP JSON-RPC request duration in seconds (`tartan.mcp.duration`).
    pub mcp_duration: Histogram<f64>,
    /// OCI registry operations (`tartan.oci.requests`).
    pub oci_requests: Counter<u64>,
}

impl TartanMetrics {
    /// Creates a new [`TartanMetrics`] instrument set bound to `meter`.
    pub fn new(meter: &Meter) -> Self {
        Self {
            actor_rpc_duration: meter
                .f64_histogram("tartan.actor.rpc.duration")
                .with_description("Duration of Tartan actor RPC handlers")
                .with_unit("s")
                .build(),
            actor_rpc_errors: meter
                .u64_counter("tartan.actor.rpc.errors")
                .with_description("Total Tartan actor RPC errors")
                .build(),
            outbox_delivery_lag: meter
                .f64_histogram("tartan.outbox.delivery.lag")
                .with_description("Lag between event recording and outbox delivery")
                .with_unit("s")
                .build(),
            outbox_retries: meter
                .u64_counter("tartan.outbox.retries")
                .with_description("Total outbox delivery retries scheduled")
                .build(),
            extension_call_duration: meter
                .f64_histogram("tartan.extension.call.duration")
                .with_description("Duration of WebAssembly extension export invocations")
                .with_unit("s")
                .build(),
            extension_fuel_consumed: meter
                .u64_histogram("tartan.extension.fuel.consumed")
                .with_description("Wasmtime fuel units consumed by an extension call")
                .build(),
            ci_attempt_duration: meter
                .f64_histogram("tartan.ci.attempt.duration")
                .with_description("Wall-clock duration of CI runner attempts")
                .with_unit("s")
                .build(),
            ci_attempt_outcomes: meter
                .u64_counter("tartan.ci.attempt.outcomes")
                .with_description("Total CI attempt terminal outcomes")
                .build(),
            http_client_duration: meter
                .f64_histogram("tartan.http.client.duration")
                .with_description("Duration of outbound HTTP requests")
                .with_unit("s")
                .build(),
            jetstream_events: meter
                .u64_counter("tartan.jetstream.events")
                .with_description("Jetstream events processed by the gateway")
                .build(),
            ci_sweeper_reaped: meter
                .u64_counter("tartan.ci.sweeper.reaped")
                .with_description("Orphaned CI runner instances reaped by the sweeper")
                .build(),
            identity_auth: meter
                .u64_counter("tartan.identity.auth")
                .with_description("Identity authentication and sign-in attempts")
                .build(),
            proof_cache_requests: meter
                .u64_counter("tartan.proof_cache.requests")
                .with_description("Proof-reuse cache requests and evictions")
                .build(),
            git_cache_ops: meter
                .u64_counter("tartan.git_cache.ops")
                .with_description("Git object cache operations")
                .build(),
            git_cache_duration: meter
                .f64_histogram("tartan.git_cache.duration")
                .with_description("Duration of Git object cache operations")
                .with_unit("s")
                .build(),
            sqlite_tx_duration: meter
                .f64_histogram("tartan.sqlite.tx.duration")
                .with_description("Duration of actor SQLite transactions")
                .with_unit("s")
                .build(),
            mcp_requests: meter
                .u64_counter("tartan.mcp.requests")
                .with_description("MCP JSON-RPC requests and OAuth exchanges")
                .build(),
            mcp_duration: meter
                .f64_histogram("tartan.mcp.duration")
                .with_description("Duration of MCP JSON-RPC requests")
                .with_unit("s")
                .build(),
            oci_requests: meter
                .u64_counter("tartan.oci.requests")
                .with_description("OCI registry requests")
                .build(),
        }
    }

    /// Records the duration and optional error of an actor RPC handler.
    pub fn record_actor_rpc(&self, actor: &str, action: &str, duration: Duration, ok: bool) {
        let attrs = [
            KeyValue::new("actor", actor.to_owned()),
            KeyValue::new("action", action.to_owned()),
            KeyValue::new("status", if ok { "ok" } else { "error" }),
        ];
        self.actor_rpc_duration
            .record(duration.as_secs_f64(), &attrs);
        if !ok {
            self.actor_rpc_errors.add(1, &attrs[..2]);
        }
    }

    /// Records outbox delivery lag for a delivered event batch.
    pub fn record_outbox_delivery_lag(
        &self,
        source_kind: &str,
        recipient_kind: &str,
        lag: Duration,
    ) {
        let attrs = [
            KeyValue::new("source_kind", source_kind.to_owned()),
            KeyValue::new("recipient_kind", recipient_kind.to_owned()),
        ];
        self.outbox_delivery_lag.record(lag.as_secs_f64(), &attrs);
    }

    /// Records a scheduled outbox delivery retry.
    pub fn record_outbox_retry(&self, source_kind: &str) {
        self.outbox_retries
            .add(1, &[KeyValue::new("source_kind", source_kind.to_owned())]);
    }

    /// Records duration and fuel consumed by a single extension export call.
    pub fn record_extension_call(
        &self,
        extension_id: &str,
        export: &str,
        outcome: &str,
        duration: Duration,
        fuel_consumed: u64,
    ) {
        let attrs = [
            KeyValue::new("extension_id", extension_id.to_owned()),
            KeyValue::new("export", export.to_owned()),
            KeyValue::new("outcome", outcome.to_owned()),
        ];
        self.extension_call_duration
            .record(duration.as_secs_f64(), &attrs);
        self.extension_fuel_consumed.record(fuel_consumed, &attrs);
    }

    /// Records the terminal outcome and duration of a CI attempt.
    pub fn record_ci_attempt(&self, outcome: &str, duration: Duration) {
        let attrs = [KeyValue::new("outcome", outcome.to_owned())];
        self.ci_attempt_duration
            .record(duration.as_secs_f64(), &attrs);
        self.ci_attempt_outcomes.add(1, &attrs);
    }

    /// Records an outbound HTTP client request duration.
    pub fn record_http_client(
        &self,
        service: &str,
        method: &str,
        status: Option<u16>,
        duration: Duration,
    ) {
        let status_class = match status {
            Some(code) => format!("{}xx", code / 100),
            None => "error".to_owned(),
        };
        let attrs = [
            KeyValue::new("service", service.to_owned()),
            KeyValue::new("http.request.method", method.to_owned()),
            KeyValue::new("http.response.status_class", status_class),
        ];
        self.http_client_duration
            .record(duration.as_secs_f64(), &attrs);
    }

    /// Records a Jetstream event processed by the gateway.
    pub fn record_jetstream_event(&self, kind: &str, outcome: &str) {
        self.jetstream_events.add(
            1,
            &[
                KeyValue::new("kind", kind.to_owned()),
                KeyValue::new("outcome", outcome.to_owned()),
            ],
        );
    }

    /// Records orphaned CI runner instances reaped by the periodic sweeper.
    pub fn record_ci_sweeper_reaped(&self, count: u64, reason_kind: &str) {
        if count > 0 {
            self.ci_sweeper_reaped
                .add(count, &[KeyValue::new("reason", reason_kind.to_owned())]);
        }
    }

    /// Records an identity authentication or sign-in attempt.
    pub fn record_identity_auth(&self, kind: &'static str, outcome: &'static str) {
        let attrs = [
            KeyValue::new("kind", kind),
            KeyValue::new("outcome", outcome),
        ];
        self.identity_auth.add(1, &attrs);
    }

    /// Records a single proof-reuse cache event (`hit`, `miss`, `coalesced`, or `evict`).
    pub fn record_proof_cache(&self, result: &'static str) {
        self.proof_cache_requests
            .add(1, &[KeyValue::new("result", result)]);
    }

    /// Records `count` proof-reuse cache events (e.g. bulk evictions).
    pub fn record_proof_cache_count(&self, result: &'static str, count: u64) {
        if count > 0 {
            self.proof_cache_requests
                .add(count, &[KeyValue::new("result", result)]);
        }
    }

    /// Records a Git object cache operation count and duration.
    pub fn record_git_cache_op(&self, op: &'static str, outcome: &'static str, duration: Duration) {
        let attrs = [KeyValue::new("op", op), KeyValue::new("outcome", outcome)];
        self.git_cache_ops.add(1, &attrs);
        self.git_cache_duration
            .record(duration.as_secs_f64(), &attrs);
    }

    /// Records an actor SQLite transaction duration.
    pub fn record_sqlite_tx(
        &self,
        actor: &'static str,
        tx_name: &'static str,
        outcome: &'static str,
        duration: Duration,
    ) {
        let attrs = [
            KeyValue::new("actor", actor),
            KeyValue::new("tx_name", tx_name),
            KeyValue::new("outcome", outcome),
        ];
        self.sqlite_tx_duration
            .record(duration.as_secs_f64(), &attrs);
    }

    /// Records an MCP JSON-RPC request count and duration.
    pub fn record_mcp_request(
        &self,
        method: &str,
        tool: Option<&str>,
        outcome: &'static str,
        duration: Duration,
    ) {
        if let Some(tool) = tool {
            let attrs = [
                KeyValue::new("method", method.to_owned()),
                KeyValue::new("tool", tool.to_owned()),
                KeyValue::new("outcome", outcome),
            ];
            self.mcp_requests.add(1, &attrs);
            self.mcp_duration.record(duration.as_secs_f64(), &attrs);
        } else {
            let attrs = [
                KeyValue::new("method", method.to_owned()),
                KeyValue::new("outcome", outcome),
            ];
            self.mcp_requests.add(1, &attrs);
            self.mcp_duration.record(duration.as_secs_f64(), &attrs);
        }
    }

    /// Records an OCI registry request.
    pub fn record_oci_request(&self, op: &'static str, outcome: &'static str) {
        let attrs = [KeyValue::new("op", op), KeyValue::new("outcome", outcome)];
        self.oci_requests.add(1, &attrs);
    }
}

static GLOBAL_METRICS: RwLock<Option<Arc<TartanMetrics>>> = RwLock::new(None);

/// Rebuilds the cached global [`TartanMetrics`] against the current global meter provider.
///
/// Called automatically by [`crate::init`] after installing `SdkMeterProvider`.
pub(crate) fn refresh_global_metrics() {
    let meter = global::meter("tartan");
    let fresh = Arc::new(TartanMetrics::new(&meter));
    let mut guard = GLOBAL_METRICS
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    *guard = Some(fresh);
}

/// Returns the shared [`TartanMetrics`] handle bound to the global OpenTelemetry meter provider.
pub fn metrics() -> Arc<TartanMetrics> {
    {
        let guard = GLOBAL_METRICS
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(m) = guard.as_ref() {
            return Arc::clone(m);
        }
    }
    let meter = global::meter("tartan");
    let created = Arc::new(TartanMetrics::new(&meter));
    let mut guard = GLOBAL_METRICS
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    Arc::clone(guard.get_or_insert(created))
}

#[cfg(test)]
mod tests {
    use super::*;
    use opentelemetry::metrics::MeterProvider as _;
    use opentelemetry_sdk::metrics::{InMemoryMetricExporter, PeriodicReader, SdkMeterProvider};

    #[test]
    fn core_metrics_register_and_export() {
        let exporter = InMemoryMetricExporter::default();
        let reader = PeriodicReader::builder(exporter.clone()).build();
        let provider = SdkMeterProvider::builder().with_reader(reader).build();
        let meter = provider.meter("tartan-test");
        let m = TartanMetrics::new(&meter);

        m.record_actor_rpc("repo", "recordRefEvents", Duration::from_millis(12), true);
        m.record_actor_rpc("repo", "recordRefEvents", Duration::from_millis(5), false);
        m.record_outbox_delivery_lag("repo", "extension", Duration::from_millis(25));
        m.record_outbox_retry("repo");
        m.record_extension_call(
            "issues",
            "call-tool",
            "ok",
            Duration::from_millis(8),
            42_000,
        );
        m.record_ci_attempt("passed", Duration::from_secs(30));
        m.record_http_client("walgit", "GET", Some(200), Duration::from_millis(15));
        m.record_jetstream_event("commit", "reproved");
        m.record_ci_sweeper_reaped(1, "terminal");
        m.record_identity_auth("browser_session", "ok");
        m.record_identity_auth("token", "denied");
        m.record_proof_cache("hit");
        m.record_proof_cache("miss");
        m.record_proof_cache("coalesced");
        m.record_proof_cache_count("evict", 2);
        m.record_git_cache_op("fetch", "ok", Duration::from_millis(40));
        m.record_sqlite_tx("repo", "record_ref_events", "ok", Duration::from_millis(3));
        m.record_mcp_request(
            "tools/call",
            Some("get_clone_info"),
            "ok",
            Duration::from_millis(10),
        );
        m.record_mcp_request("initialize", None, "ok", Duration::from_millis(1));
        m.record_oci_request("manifest_get", "ok");

        provider.force_flush().expect("flush metrics");
        let finished = exporter.get_finished_metrics().expect("read metrics");
        let names: Vec<String> = finished
            .iter()
            .flat_map(|rm| rm.scope_metrics.iter())
            .flat_map(|sm| sm.metrics.iter())
            .map(|metric| metric.name.to_string())
            .collect();

        for expected in [
            "tartan.actor.rpc.duration",
            "tartan.actor.rpc.errors",
            "tartan.outbox.delivery.lag",
            "tartan.outbox.retries",
            "tartan.extension.call.duration",
            "tartan.extension.fuel.consumed",
            "tartan.ci.attempt.duration",
            "tartan.ci.attempt.outcomes",
            "tartan.http.client.duration",
            "tartan.jetstream.events",
            "tartan.ci.sweeper.reaped",
            "tartan.identity.auth",
            "tartan.proof_cache.requests",
            "tartan.git_cache.ops",
            "tartan.git_cache.duration",
            "tartan.sqlite.tx.duration",
            "tartan.mcp.requests",
            "tartan.mcp.duration",
            "tartan.oci.requests",
        ] {
            assert!(
                names.iter().any(|n| n == expected),
                "missing metric {expected} in {names:?}"
            );
        }
        let _ = provider.shutdown();
    }
}
