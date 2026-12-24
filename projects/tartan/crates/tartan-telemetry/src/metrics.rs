//! Core OpenTelemetry metric instruments shared across the Tartan stack.

use std::sync::{Arc, RwLock};
use std::time::Duration;

use opentelemetry::metrics::{Counter, Gauge, Histogram, Meter, UpDownCounter};
use opentelemetry::{KeyValue, global};

/// Histogram boundaries in seconds, from a local SQLite statement to a slow CI-sized wait. The
/// SDK's own boundaries assume milliseconds and put everything under five seconds together.
const SECONDS: [f64; 19] = [
    0.001, 0.0025, 0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0, 20.0, 30.0, 60.0,
    120.0, 300.0, 600.0,
];
/// Boundaries in seconds for work that takes minutes.
const LONG_SECONDS: [f64; 15] = [
    1.0, 5.0, 15.0, 30.0, 60.0, 120.0, 180.0, 300.0, 450.0, 600.0, 900.0, 1_200.0, 1_800.0,
    2_700.0, 3_600.0,
];
/// One boundary per CI slot, up to the 16 builds of 4 vCPU that the Namespace account's 64 vCPU can
/// run. They don't follow `max_concurrent`: points with other boundaries can't be added up.
const CI_SLOTS: [f64; 16] = [
    1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 10.0, 11.0, 12.0, 13.0, 14.0, 15.0, 16.0,
];
/// Boundaries in Wasmtime fuel units.
const FUEL: [f64; 11] = [1e4, 1e5, 5e5, 1e6, 5e6, 1e7, 5e7, 1e8, 5e8, 1e9, 1e10];
/// Boundaries in bytes.
const BYTES: [f64; 10] = [
    1_024.0,
    8_192.0,
    65_536.0,
    262_144.0,
    1_048_576.0,
    4_194_304.0,
    16_777_216.0,
    67_108_864.0,
    268_435_456.0,
    1_073_741_824.0,
];

/// Core OpenTelemetry metrics for Tartan's actors, outbox, extensions, CI runner, and HTTP clients.
#[derive(Clone, Debug)]
pub struct TartanMetrics {
    /// Duration of Rivet actor RPC handlers in seconds (`tartan.actor.rpc.duration`).
    pub actor_rpc_duration: Histogram<f64>,
    /// Duration of calls to actors where they are made, the engine's part included, in seconds
    /// (`tartan.actor.call.duration`).
    pub actor_call_duration: Histogram<f64>,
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
    /// Reconciliation failures by bounded operation name.
    pub ci_wake_failures: Counter<u64>,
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
    /// Duration of long operations such as registering an extension (`tartan.operation.duration`).
    pub operation_duration: Histogram<f64>,
    /// Duration of each step of a long operation (`tartan.operation.step.duration`).
    pub operation_step_duration: Histogram<f64>,
    /// Compiled extension lookups: hit, miss, or waited for another load (`tartan.extension.cache.requests`).
    pub extension_cache_requests: Counter<u64>,
    /// Size of extension components when compiled (`tartan.extension.component.size`).
    pub extension_component_size: Histogram<u64>,
    /// Time extension calls waited for the installation to be free (`tartan.extension.lock.wait`).
    pub extension_lock_wait: Histogram<f64>,
    /// Duration of object store requests, including reading the object (`tartan.object_store.duration`).
    pub object_store_duration: Histogram<f64>,
    /// Bytes read from and written to the object store (`tartan.object_store.io`).
    pub object_store_io: Counter<u64>,
    /// Time to the response headers of HTTP requests (`http.server.request.duration`).
    pub http_server_duration: Histogram<f64>,
    /// Time from the response headers to the end of the body (`tartan.http.server.body.duration`).
    pub http_server_body_duration: Histogram<f64>,
    /// Bytes sent in response bodies (`http.server.response.body.size`).
    pub http_server_body_size: Histogram<u64>,
    /// HTTP requests being answered, bodies included (`http.server.active_requests`).
    pub http_server_active: UpDownCounter<i64>,
    /// Time CI attempts waited for a runner (`tartan.ci.queue.duration`).
    pub ci_queue_duration: Histogram<f64>,
    /// Time the runner backend took to create an instance (`tartan.ci.dispatch.duration`).
    pub ci_dispatch_duration: Histogram<f64>,
    /// CI runner slots in use at each grant, the new one included (`tartan.ci.slots.at_grant`).
    pub ci_slots_at_grant: Histogram<u64>,
    /// The limit of CI runner slots when it was last looked at (`tartan.ci.slots.limit`).
    pub ci_slots_limit: Gauge<u64>,
    /// Pushes to other Git hosts by what came of them (`tartan.remote_push.results`).
    pub remote_push_results: Counter<u64>,
    /// Age of the newest Jetstream event received (`tartan.jetstream.lag`).
    pub jetstream_lag: Gauge<f64>,
    /// Time blocking work waited for a thread (`tartan.runtime.blocking.wait`).
    pub blocking_wait: Histogram<f64>,
    /// How late the async runtime wakes a sleeping task (`tartan.runtime.delay`).
    pub runtime_delay: Histogram<f64>,
}

impl TartanMetrics {
    /// Creates a new [`TartanMetrics`] instrument set bound to `meter`.
    pub fn new(meter: &Meter) -> Self {
        Self {
            actor_rpc_duration: meter
                .f64_histogram("tartan.actor.rpc.duration")
                .with_description("Duration of Tartan actor RPC handlers")
                .with_unit("s")
                .with_boundaries(SECONDS.to_vec())
                .build(),
            actor_call_duration: meter
                .f64_histogram("tartan.actor.call.duration")
                .with_description("Duration of calls to Tartan's actors, as their callers see it")
                .with_unit("s")
                .with_boundaries(SECONDS.to_vec())
                .build(),
            actor_rpc_errors: meter
                .u64_counter("tartan.actor.rpc.errors")
                .with_description("Total Tartan actor RPC errors")
                .build(),
            outbox_delivery_lag: meter
                .f64_histogram("tartan.outbox.delivery.lag")
                .with_description("Lag between event recording and outbox delivery")
                .with_unit("s")
                .with_boundaries(SECONDS.to_vec())
                .build(),
            outbox_retries: meter
                .u64_counter("tartan.outbox.retries")
                .with_description("Total outbox delivery retries scheduled")
                .build(),
            extension_call_duration: meter
                .f64_histogram("tartan.extension.call.duration")
                .with_description("Duration of WebAssembly extension export invocations")
                .with_unit("s")
                .with_boundaries(SECONDS.to_vec())
                .build(),
            extension_fuel_consumed: meter
                .u64_histogram("tartan.extension.fuel.consumed")
                .with_description("Wasmtime fuel units consumed by an extension call")
                .with_boundaries(FUEL.to_vec())
                .build(),
            ci_attempt_duration: meter
                .f64_histogram("tartan.ci.attempt.duration")
                .with_description("Wall-clock duration of CI runner attempts")
                .with_unit("s")
                .with_boundaries(LONG_SECONDS.to_vec())
                .build(),
            ci_attempt_outcomes: meter
                .u64_counter("tartan.ci.attempt.outcomes")
                .with_description("Total CI attempt terminal outcomes")
                .build(),
            http_client_duration: meter
                .f64_histogram("tartan.http.client.duration")
                .with_description("Duration of outbound HTTP requests")
                .with_unit("s")
                .with_boundaries(SECONDS.to_vec())
                .build(),
            jetstream_events: meter
                .u64_counter("tartan.jetstream.events")
                .with_description("Jetstream events processed by the gateway")
                .build(),
            ci_wake_failures: meter
                .u64_counter("tartan.ci.wake.failures")
                .with_description("Failed CI reconciliation and wake operations")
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
                .with_boundaries(SECONDS.to_vec())
                .build(),
            sqlite_tx_duration: meter
                .f64_histogram("tartan.sqlite.tx.duration")
                .with_description("Duration of actor SQLite transactions")
                .with_unit("s")
                .with_boundaries(SECONDS.to_vec())
                .build(),
            mcp_requests: meter
                .u64_counter("tartan.mcp.requests")
                .with_description("MCP JSON-RPC requests and OAuth exchanges")
                .build(),
            mcp_duration: meter
                .f64_histogram("tartan.mcp.duration")
                .with_description("Duration of MCP JSON-RPC requests")
                .with_unit("s")
                .with_boundaries(SECONDS.to_vec())
                .build(),
            oci_requests: meter
                .u64_counter("tartan.oci.requests")
                .with_description("OCI registry requests")
                .build(),
            operation_duration: meter
                .f64_histogram("tartan.operation.duration")
                .with_description("Duration of long operations such as registering an extension")
                .with_unit("s")
                .with_boundaries(SECONDS.to_vec())
                .build(),
            operation_step_duration: meter
                .f64_histogram("tartan.operation.step.duration")
                .with_description("Duration of each step of a long operation")
                .with_unit("s")
                .with_boundaries(SECONDS.to_vec())
                .build(),
            extension_cache_requests: meter
                .u64_counter("tartan.extension.cache.requests")
                .with_description(
                    "Compiled extension lookups: hit, miss, or waited for another load",
                )
                .build(),
            extension_component_size: meter
                .u64_histogram("tartan.extension.component.size")
                .with_description("Size of extension components when compiled")
                .with_unit("By")
                .with_boundaries(BYTES.to_vec())
                .build(),
            extension_lock_wait: meter
                .f64_histogram("tartan.extension.lock.wait")
                .with_description("Time extension calls waited for the installation to be free")
                .with_unit("s")
                .with_boundaries(SECONDS.to_vec())
                .build(),
            object_store_duration: meter
                .f64_histogram("tartan.object_store.duration")
                .with_description("Duration of object store requests, including reading the object")
                .with_unit("s")
                .with_boundaries(SECONDS.to_vec())
                .build(),
            object_store_io: meter
                .u64_counter("tartan.object_store.io")
                .with_description("Bytes read from and written to the object store")
                .with_unit("By")
                .build(),
            http_server_duration: meter
                .f64_histogram("http.server.request.duration")
                .with_description("Time to the response headers of HTTP requests")
                .with_unit("s")
                .with_boundaries(SECONDS.to_vec())
                .build(),
            http_server_body_duration: meter
                .f64_histogram("tartan.http.server.body.duration")
                .with_description("Time from the response headers to the end of the body")
                .with_unit("s")
                .with_boundaries(SECONDS.to_vec())
                .build(),
            http_server_body_size: meter
                .u64_histogram("http.server.response.body.size")
                .with_description("Bytes sent in response bodies")
                .with_unit("By")
                .with_boundaries(BYTES.to_vec())
                .build(),
            http_server_active: meter
                .i64_up_down_counter("http.server.active_requests")
                .with_description("HTTP requests being answered, bodies included")
                .build(),
            ci_queue_duration: meter
                .f64_histogram("tartan.ci.queue.duration")
                .with_description("Time CI attempts waited for a runner")
                .with_unit("s")
                .with_boundaries(LONG_SECONDS.to_vec())
                .build(),
            ci_dispatch_duration: meter
                .f64_histogram("tartan.ci.dispatch.duration")
                .with_description("Time the runner backend took to create an instance")
                .with_unit("s")
                .with_boundaries(SECONDS.to_vec())
                .build(),
            ci_slots_at_grant: meter
                .u64_histogram("tartan.ci.slots.at_grant")
                .with_description("CI runner slots in use at each grant, the new one included")
                .with_boundaries(CI_SLOTS.to_vec())
                .build(),
            ci_slots_limit: meter
                .u64_gauge("tartan.ci.slots.limit")
                .with_description("Limit of CI runner slots, when one is asked for or it changes")
                .build(),
            remote_push_results: meter
                .u64_counter("tartan.remote_push.results")
                .with_description("Pushes to other Git hosts by what came of them")
                .build(),
            jetstream_lag: meter
                .f64_gauge("tartan.jetstream.lag")
                .with_description("Age of the newest Jetstream event received")
                .with_unit("s")
                .build(),
            blocking_wait: meter
                .f64_histogram("tartan.runtime.blocking.wait")
                .with_description("Time blocking work waited for a thread")
                .with_unit("s")
                .with_boundaries(SECONDS.to_vec())
                .build(),
            runtime_delay: meter
                .f64_histogram("tartan.runtime.delay")
                .with_description("How late the async runtime wakes a sleeping task")
                .with_unit("s")
                .with_boundaries(SECONDS.to_vec())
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

    /// Records a call to an actor, timed where it was made.
    pub fn record_actor_call(&self, actor: &str, action: &str, duration: Duration, ok: bool) {
        self.actor_call_duration.record(
            duration.as_secs_f64(),
            &[
                KeyValue::new("actor", actor.to_owned()),
                KeyValue::new("action", action.to_owned()),
                KeyValue::new("status", if ok { "ok" } else { "error" }),
            ],
        );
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

    /// Records the limit of CI runner slots, and the slots in use if one was just granted, the new
    /// one included.
    pub fn record_ci_slots(&self, limit: u32, granted: Option<u32>) {
        self.ci_slots_limit.record(u64::from(limit), &[]);
        if let Some(in_use) = granted {
            self.ci_slots_at_grant.record(u64::from(in_use), &[]);
        }
    }

    /// Count failures by stage. Repository identifiers stay in logs.
    pub fn record_ci_wake_failure(&self, stage: &'static str) {
        self.ci_wake_failures
            .add(1, &[KeyValue::new("stage", stage)]);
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

    /// Records how a compiled extension was found: `hit`, `miss` or `waited`.
    pub fn record_extension_cache(&self, result: &'static str) {
        self.extension_cache_requests
            .add(1, &[KeyValue::new("result", result)]);
    }

    /// Records how long an extension call waited for its installation's lock.
    pub fn record_extension_lock_wait(&self, call: &'static str, wait: Duration) {
        self.extension_lock_wait
            .record(wait.as_secs_f64(), &[KeyValue::new("call", call)]);
    }

    /// Records an object store request. `area` is the first segment of the object's path.
    pub fn record_object_store(
        &self,
        op: &'static str,
        area: &str,
        outcome: &'static str,
        duration: Duration,
    ) {
        self.object_store_duration.record(
            duration.as_secs_f64(),
            &[
                KeyValue::new("op", op),
                KeyValue::new("area", area.to_owned()),
                KeyValue::new("outcome", outcome),
            ],
        );
    }

    /// Records bytes moved to (`write`) or from (`read`) the object store.
    pub fn record_object_store_io(&self, direction: &'static str, area: &str, bytes: u64) {
        self.object_store_io.add(
            bytes,
            &[
                KeyValue::new("direction", direction),
                KeyValue::new("area", area.to_owned()),
            ],
        );
    }

    /// Records a push to another Git host: `pushed`, `partly_refused`, or why it reached no ref.
    pub fn record_remote_push(&self, result: String) {
        self.remote_push_results
            .add(1, &[KeyValue::new("result", result)]);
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
    use opentelemetry_sdk::metrics::{
        InMemoryMetricExporter, InMemoryMetricExporterBuilder, PeriodicReader, SdkMeterProvider,
        Temporality, data,
    };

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
        m.record_extension_cache("miss");
        m.record_extension_lock_wait("act", Duration::from_millis(2));
        m.record_object_store("get", "packages", "ok", Duration::from_millis(20));
        m.record_object_store_io("read", "packages", 1024);
        m.record_remote_push("pushed".to_owned());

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
            "tartan.extension.cache.requests",
            "tartan.extension.lock.wait",
            "tartan.object_store.duration",
            "tartan.object_store.io",
            "tartan.remote_push.results",
        ] {
            assert!(
                names.iter().any(|n| n == expected),
                "missing metric {expected} in {names:?}"
            );
        }
        let _ = provider.shutdown();
    }

    /// With delta metrics, a peak between two exports is kept, more slots than buckets still give
    /// the true maximum, and up-and-down counters stay totals.
    #[test]
    fn ci_slots_keep_their_peak() {
        let exporter = InMemoryMetricExporterBuilder::new()
            .with_temporality(Temporality::Delta)
            .build();
        let reader = PeriodicReader::builder(exporter.clone()).build();
        let provider = SdkMeterProvider::builder().with_reader(reader).build();
        let m = TartanMetrics::new(&provider.meter("tartan-test"));

        for in_use in [1, 2, 3] {
            m.record_ci_slots(6, Some(in_use));
        }
        m.record_ci_slots(6, None);
        m.http_server_active.add(2, &[]);
        provider.force_flush().expect("flush");
        m.record_ci_slots(24, Some(20));
        m.http_server_active.add(1, &[]);
        provider.force_flush().expect("flush");
        provider.force_flush().expect("flush");

        let exports = exporter.get_finished_metrics().expect("metrics");
        let find = |name: &str| -> Vec<_> {
            exports
                .iter()
                .flat_map(|export| &export.scope_metrics)
                .flat_map(|scope| &scope.metrics)
                .filter(|metric| metric.name == name)
                .collect()
        };
        let grants: Vec<_> = find("tartan.ci.slots.at_grant")
            .iter()
            .flat_map(|metric| {
                let data = metric.data.as_any().downcast_ref::<data::Histogram<u64>>();
                data.expect("histogram").data_points.clone()
            })
            .collect();
        assert_eq!(grants.len(), 2, "nothing is exported without a grant");
        assert_eq!((grants[0].count, grants[0].max), (3, Some(3)));
        assert_eq!(grants[0].bucket_counts[..4], [1, 1, 1, 0]);
        assert_eq!((grants[1].count, grants[1].max), (1, Some(20)));
        assert_eq!(grants[1].bucket_counts[16], 1);
        assert_eq!(grants[0].bounds, grants[1].bounds);

        let limits: Vec<_> = find("tartan.ci.slots.limit")
            .iter()
            .flat_map(|metric| {
                let data = metric.data.as_any().downcast_ref::<data::Gauge<u64>>();
                data.expect("gauge").data_points.clone()
            })
            .map(|point| point.value)
            .collect();
        assert_eq!(limits, [6, 24], "no reading while nothing asks");

        let active: Vec<_> = find("http.server.active_requests")
            .iter()
            .flat_map(|metric| {
                let data = metric.data.as_any().downcast_ref::<data::Sum<i64>>();
                data.expect("sum").data_points.clone()
            })
            .map(|point| point.value)
            .collect();
        assert_eq!(active, [2, 3, 3], "a total, not a change");
        let _ = provider.shutdown();
    }
}
