## ADDED Requirements

### Requirement: Prevent self-observability recursion
`telemetry-collector` SHALL report its own runtime failures without depending on itself or Basin. It SHALL NOT declare a `TELEMETRY` service binding, wrap its handlers with `withTelemetry`, or configure any Cloudflare observability export destination targeting `telemetry.rawkode.tools`. Its `wrangler.jsonc` SHALL keep `observability.logs.enabled: true` and `observability.traces.enabled: true` with `persist: true` and `destinations: []`.

#### Scenario: Collector config checked in automated tests
- **WHEN** `test/e2e.mjs` inspects the collector's `wrangler.jsonc`
- **THEN** it confirms no `TELEMETRY` binding exists, `observability.logs.enabled` and `observability.traces.enabled` are `true`, and no destination points to `telemetry.rawkode.tools`

### Requirement: Emit PII-free structured diagnostics
Every handled request and internal failure SHALL emit a structured JSON log record to Cloudflare Workers Logs containing `surface`, `signal`, `project` (or `"unknown"`), `status`, `reason`, `rows`, `dropped`, and `duration_ms`. Diagnostic logs SHALL NOT include raw request bodies, `Authorization` headers, `X-CF-Telemetry-Token`, `X-Sentry-Auth`, public key values, cookies, or raw client IP addresses.

#### Scenario: Rejected request with secret headers and seeded PII
- **WHEN** a request carrying a secret token, cookie, email address, and raw client IP fails with `401` or `400`
- **THEN** the emitted structured log records the status and reason code and contains none of the token, cookie, email address, or raw client IP

### Requirement: Expose minimal readiness probe
The public handler SHALL expose `GET /status`, returning `200` with `{"status":"ok"}` when required pipeline and rate-limit bindings are present and `503` with `{"status":"degraded"}` when any required binding is missing, without revealing binding names, secrets, or issuer configuration. Non-`GET` methods on `/status` SHALL return `405`.

#### Scenario: Missing pipeline binding during deploy misconfiguration
- **WHEN** a caller requests `GET /status` while `ERRORS` or `PUBLIC_IP_QUOTA` is unbound
- **THEN** the collector returns `503` with `{"status":"degraded"}` and leaks no binding name or secret

#### Scenario: Healthy readiness probe
- **WHEN** a monitor requests `GET /status` while all required bindings are present
- **THEN** the collector returns `200` with `{"status":"ok"}`

### Requirement: Alert independently of Basin
Production alerting for `telemetry-collector` SHALL combine Cloudflare Workers Issues/Log alerts (uncaught exceptions, `503` spikes, and `401`/`429` spikes) with a scheduled Tartan monitor on `GET /status` and existing `scheduleIssues: true` on the `summaries` and `retention` pipelines.

#### Scenario: Collector outage while Basin pipelines are degraded
- **WHEN** pipeline writes fail repeatedly and `503` counts spike
- **THEN** Cloudflare alerts and the Tartan `/status` monitor can report the outage without writing to Basin
