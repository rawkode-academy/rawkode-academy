## ADDED Requirements

### Requirement: Accept bounded OTLP protobuf and JSON
The collector SHALL accept `application/json` and `application/x-protobuf` (`identity` or `gzip`) on `POST /v1/traces` (all permitted OTLP auth modes) and `POST /v1/metrics` (OIDC only). Responses on `200` SHALL return an empty `application/x-protobuf` body for protobuf requests or `{}` for JSON requests.

#### Scenario: cuenv-style protobuf trace export
- **WHEN** a caller sends a gzipped `ExportTraceServiceRequest` with `content-type: application/x-protobuf` and valid authentication to `/v1/traces`
- **THEN** the collector decodes the spans with exact nanosecond timestamps and lowercase hex IDs, writes scrubbed rows to `SPANS`, and responds `200` with `content-type: application/x-protobuf` and an empty body

#### Scenario: Unsupported media type or encoding
- **WHEN** a caller sends an unsupported `content-type` or `content-encoding` to `/v1/traces` or `/v1/metrics`
- **THEN** the collector returns `415` and writes no row

### Requirement: Enforce safe protobuf decoding bounds
The protobuf decoder SHALL be static, pure TypeScript with no `eval` or dynamic code generation. It SHALL accept only wire types `0`, `1`, `2`, and `5`, cap nesting depth at 16, cap varints at 10 bytes, validate slice bounds before reading, decode 64-bit timestamps with `BigInt`, and convert binary IDs to lowercase hex while dropping all-zero `trace_id` or `span_id`.

#### Scenario: Malformed, deeply nested, or oversized protobuf payload
- **WHEN** a caller sends a truncated protobuf buffer, deprecated wire types `3`/`4`, an 11-byte varint, nesting depth above 16, or a gzip stream exceeding compressed or unpacked byte caps
- **THEN** the collector refuses with `400` (malformed/depth) or `413` (compressed/unpacked size) and writes no row

### Requirement: Authenticate and scrub Cloudflare Workers OTLP traces
The collector SHALL accept Cloudflare Workers Observability OTLP/JSON batches on `POST /v1/traces` with `X-CF-Telemetry-Token` verified in constant time (supporting dual-secret rotation). It SHALL map `resource.attributes["service.name"]` through `CF_WORKER_PROJECTS`, drop raw URL and IP attributes (`url.full`, `http.url`, `url.query`, `http.target`, `client.address`, `network.peer.address`, `net.peer.ip`, `http.client_ip`, `cloudflare.connecting_ip`), and template `url.path` and `http.route`.

#### Scenario: Correlated Worker trace and error
- **WHEN** Cloudflare exports a `star-catcher` OTLP/JSON trace batch with a valid `X-CF-Telemetry-Token` containing raw `url.full`, `client.address`, and `url.path` with a numeric ID and query string
- **THEN** the collector maps the batch to project `star-catcher`, drops `url.full` and `client.address`, templates `url.path`, and stores a span whose `trace_id` matches the Worker's `telemetry.errors` row

#### Scenario: Unlisted Worker service name or bad token
- **WHEN** a trace batch carries an invalid `X-CF-Telemetry-Token` or a `service.name` absent from `CF_WORKER_PROJECTS`
- **THEN** the collector returns `401` (bad token) or `403` (unlisted Worker) and writes no row

### Requirement: Configure Worker trace correlation and sampling
`@rawkodeacademy/worker-telemetry` SHALL omit `tracesSampleRate` and `tracesSampler` so `@sentry/cloudflare` inherits Cloudflare's native invocation `trace_id`. Workers enabling native OTLP export SHALL set `persist: false` and an explicit `head_sampling_rate` (`0.1` default HTTP, `1.0` low-frequency cron/staging, `0.01`-`0.05` high-traffic edge).

#### Scenario: Worker inherits native invocation trace ID
- **WHEN** a Worker uses `withTelemetry` alongside `observability.traces.enabled: true` and `destinations: ["basin-traces"]`
- **THEN** the SDK emits errors carrying Cloudflare's invocation `trace_id` without starting a separate Sentry trace engine

### Requirement: Accept public-key OTLP traces
The collector SHALL accept `POST /v1/traces` with `X-Telemetry-Key` matching an active `PUBLIC_PROJECTS` entry whose `signals` includes `"traces"`. It SHALL cap compressed bodies at 128 KiB, unpacked bodies at 256 KiB, spans at 64, attributes at 16 per span, and events at 4 per span, drop `service.instance.id` and `user_agent.original`, enforce quotas and CORS/Origin checks before reading the body, and refuse `/v1/metrics` with `403`.

#### Scenario: Valid public-key trace from CLI or browser
- **WHEN** `cuenv` posts a protobuf trace batch with an active non-browser `X-Telemetry-Key` and no `Origin` header to `/v1/traces`
- **THEN** the collector stores scrubbed spans with the configured `project`, empty `instance`, and no `user_agent.original`, and returns `200`

#### Scenario: Public key attempts metrics or exceeds span caps
- **WHEN** a caller presents `X-Telemetry-Key` on `POST /v1/metrics`, sends 65 spans on `POST /v1/traces`, or uses a revoked key
- **THEN** the collector returns `403` (metrics forbidden), `413` (over span cap), or `401` (revoked key) and writes no row

### Requirement: Refuse OTLP logs and isolate auth modes
The public handler SHALL return `404` for `POST /v1/logs` regardless of credentials. On `POST /v1/traces`, `Authorization: Bearer`, `X-CF-Telemetry-Token`, and `X-Telemetry-Key` SHALL be mutually exclusive: multiple auth headers SHALL return `401`, and failed auth in one mode SHALL NOT fall back to another.

#### Scenario: Logs route or conflicting auth headers
- **WHEN** an authenticated caller posts to `/v1/logs` or sends both `Authorization: Bearer` and `X-Telemetry-Key` to `/v1/traces`
- **THEN** the collector returns `404` (for `/v1/logs`) or `401` (for conflicting auth headers) and writes no row

#### Scenario: Point and span deduplication stability
- **WHEN** identical metric points (including two differing only in a dropped attribute) or identical `(trace_id, span_id)` spans are delivered twice
- **THEN** `point_id` remains identical on redelivery while staying distinct when dropped attributes differ, and `(trace_id, span_id)` stays identical for deduplication

#### Scenario: Multi-tier verification across sender classes
- **WHEN** CI runs unit, protobuf/gzip fuzz, property-based (allowlist, deduplication, templating, zero-PII), and `workerd` acceptance tests without production credentials
- **THEN** Worker, public-key app/browser, and OIDC trace paths pass and adversarial inputs are refused with zero seeded PII
