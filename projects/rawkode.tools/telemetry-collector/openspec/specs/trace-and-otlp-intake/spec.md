# trace-and-otlp-intake Specification

## Purpose

Bounded OTLP JSON and pure-TypeScript proto3 trace and metric intake across external OIDC services, two-phase Cloudflare Workers native OTLP export, and public-key installed or browser apps, while refusing OTLP logs.

## Requirements

### Requirement: Accept bounded OTLP protobuf and JSON
The collector SHALL accept `application/json` and `application/x-protobuf` (`identity` or `gzip`) on `POST /v1/traces` (all OTLP auth modes) and `POST /v1/metrics` (OIDC only). Numeric batch caps SHALL be 10,000 metric data points and 2,000 spans per 4 MiB OIDC/CF batch (64 spans public). Responses on `200` SHALL return an empty `application/x-protobuf` body for protobuf or `{}` for JSON.

#### Scenario: Uncompressed cuenv protobuf trace export
- **WHEN** `cuenv` (`opentelemetry-otlp 0.33.1`, `http-proto`, no `gzip-http`) posts an uncompressed `ExportTraceServiceRequest` with `content-type: application/x-protobuf` and valid authentication to `/v1/traces`
- **THEN** the collector decodes exact nanosecond timestamps and lowercase hex IDs, writes scrubbed spans, and returns `200` with `content-type: application/x-protobuf` and an empty body

#### Scenario: Gzipped protobuf, unsupported media, or over-cap batch
- **WHEN** a caller sends gzipped protobuf, an unsupported `content-type`/`content-encoding`, or 10,001 metric points / 2,001 spans
- **THEN** valid gzipped protobuf returns `200`, unsupported media/encoding returns `415`, and over-cap batches return `413` with zero rows written

### Requirement: Enforce complete safe proto3 decoding
The protobuf decoder SHALL be static, zero-`eval` pure TypeScript supporting wire types `0`, `1`, `2`, and `5`, packed (`length % 8 === 0`) and unpacked `fixed64`/`double`, `sfixed64` `as_int`, and signed `int64` `AnyValue.int_value`. It SHALL emit decimal strings for 64-bit ints, canonicalize `point.attributes` presence, reject field `0`, truncated/overflowing varints, invalid UTF-8, and depth > 16, and compute `duration_ms` via `BigInt`.

#### Scenario: Packed histograms, negative values, and differential parity
- **WHEN** a canonical protobuf encoder encodes packed `bucket_counts`/`explicit_bounds`, negative `sfixed64` `as_int`, negative `AnyValue.int_value`, empty/omitted `point.attributes`, and nanosecond span timestamps
- **THEN** `src/otlp-proto.ts` emits canonical OTLP/JSON decimal strings for all 64-bit integer fields (`intValue`, `asInt`, `count`, `bucketCounts`, timestamps) and canonicalized `point.attributes` presence
- **AND** `metricRows` and `spanRows` match OTLP/JSON output including cross-transport `point_id` parity without throwing on `BigInt` serialization

#### Scenario: Malformed protobuf or gzip bomb overflow
- **WHEN** a caller sends field `0`, wire types `3`/`4`/`6`/`7`, a truncated or 10th-byte-overflow varint, packed `fixed64` with `length % 8 !== 0`, invalid UTF-8, depth > 16, or a gzip bomb expanding past the byte cap
- **THEN** the collector returns `400` (malformed/depth/UTF-8) or `413` (preserving `Reject(413)` across `TransformStream` -> `DecompressionStream`) with zero rows written

### Requirement: Ingest Cloudflare Workers native OTLP in two phases
`cf-otlp` on `POST /v1/traces` SHALL verify constant-time `X-CF-Telemetry-Token`, `cf-otlp:ingest` quota, `application/json`, and 4 MiB cap pre-body. Post-parse, it SHALL answer `{}` and `{"resourceSpans": []}` with `200 {}`, map `project` per `resourceSpans` via `CF_WORKER_PROJECTS[service.name]`, drop unlisted entries with `unlisted_worker` logging (`project: "unknown"`) and `200 {}`, and apply a dedicated allowlist bypassing `safeAttributes()`.

#### Scenario: Destination handshake and mixed multi-Worker batch
- **WHEN** Cloudflare sends `{}` or `{"resourceSpans": []}` during setup, a create-time preflight test span or all-unlisted batch, or a batch containing one listed Worker and one unlisted Worker with a valid `X-CF-Telemetry-Token`
- **THEN** empty handshakes return `200 {}` with zero rows, all-unlisted batches (including synthetic preflight test spans) write zero rows, emit `unlisted_worker` with `project: "unknown"`, and return `200 {}`, and the mixed batch stores only the listed Worker's spans while counting and dropping the unlisted entry without poisoning the batch

#### Scenario: Explicit CF span-attribute and event allowlist scrubbing
- **WHEN** a Cloudflare span contains `network.protocol.name`, 32-hex `cloudflare.ray_id` and `faas.invocation_id`, `http.request.header.cf-connecting-ip`, `http.request.header.referer`, `db.statement`, `kv.key`, `r2.key`, `url.full`, `client.address`, `url.path` with IDs/query, and `span.events[].attributes`
- **THEN** `network.protocol.name` survives (bypassing `safeAttributes()`), `cloudflare.ray_id`/`faas.invocation_id` validate via bounded regexes (not `[hex]`), headers/SQL/KV/R2 keys/raw URLs/IPs are dropped, `url.path` is templated (or derived from `url.full`), and `span.events[].attributes` keeps only `exception.type` and scrubbed `exception.message`

### Requirement: Configure Worker trace correlation and migration
`@rawkodeacademy/worker-telemetry` SHALL omit `tracesSampleRate` and `tracesSampler` so `@sentry/cloudflare` inherits Cloudflare's invocation `trace_id`. Workers exporting traces SHALL set `persist: false` and explicit `head_sampling_rate` (`0.1` HTTP, `1.0` cron/staging, `0.01`-`0.05` edge). `star-catcher` SHALL retire `grafana-traces` and `grafana-logs` after a live staging correlation proof at `head_sampling_rate: 1.0`.

#### Scenario: Live Worker error-to-trace correlation
- **WHEN** `star-catcher` triggers a staging error with `head_sampling_rate: 1.0` and `withTelemetry` omitting `tracesSampleRate`/`tracesSampler`
- **THEN** `telemetry.errors.trace_id` matches `telemetry.spans.trace_id` for `project: "star-catcher"`

### Requirement: Accept public-key OTLP traces with CORS and quotas
`POST /v1/traces` SHALL accept `X-Telemetry-Key` (`^[a-z0-9]{32}$`) for active `PUBLIC_PROJECTS` entries with `"traces"` signal, capping at 128 KiB compressed, 256 KiB unpacked, 64 spans, 16 attributes, and 4 events, dropping `service.instance.id` and `user_agent.original`, enforcing all 3 public quotas and fail-closed `IP_HASH_SALT`/`cf-connecting-ip`, refusing `/v1/metrics` (`403`), and serving unauthenticated `OPTIONS /v1/traces` exact-origin CORS.

#### Scenario: Unauthenticated browser OPTIONS and valid public trace
- **WHEN** a browser sends an unauthenticated `OPTIONS /v1/traces` (no `X-Telemetry-Key`) whose `Origin` matches the union of `origins` across `allow_browser: true` entries with `"traces"`, followed by a `POST /v1/traces` with its active key
- **THEN** `OPTIONS` returns `204` with exact `Access-Control-Allow-Origin`, `Vary: Origin`, `Access-Control-Allow-Methods: POST, OPTIONS`, `Access-Control-Allow-Headers`, and `Access-Control-Max-Age: 600`
- **AND** `POST` returns `200` echoing `Access-Control-Allow-Origin` and `Vary: Origin`, empty `instance`, and no `user_agent.original`

#### Scenario: Public key attempts metrics, disallowed Origin, or exceeds caps
- **WHEN** a caller uses `X-Telemetry-Key` on `POST /v1/metrics`, sends 65 spans, uses a revoked key, or sends a disallowed `Origin` on `OPTIONS`/`POST`
- **THEN** the collector returns `403`, `413`, `401`, or `403` respectively with zero rows written

### Requirement: Refuse OTLP logs, isolate auth, and scope queries
The public handler SHALL return `404` for `POST /v1/logs` regardless of credentials. On `POST /v1/traces`, `Authorization: Bearer`, `X-CF-Telemetry-Token`, and `X-Telemetry-Key` SHALL be mutually exclusive (`401` if multiple headers present; zero fallback). Trace queries in `basin/queries.sql` SHALL filter by `(project, trace_id)` so public-key traces cannot pollute trusted traces.

#### Scenario: Logs route, conflicting headers, and dedup stability
- **WHEN** a caller posts to `/v1/logs`, sends conflicting auth headers to `/v1/traces`, or redelivers identical metric points and `(trace_id, span_id)` spans
- **THEN** `/v1/logs` returns `404`, conflicting auth returns `401`, `point_id` stays identical on redelivery (distinct when dropped attributes differ), and `(trace_id, span_id)` stays deterministic
