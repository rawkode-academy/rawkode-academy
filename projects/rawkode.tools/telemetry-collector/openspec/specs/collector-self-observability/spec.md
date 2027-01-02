# collector-self-observability Specification

## Purpose

Independent failure reporting for telemetry-collector with bounded trace sampling and Workers Issues, hardened /status readiness probe, standalone Tartan monitor, PII-free structured diagnostics, and anti-recursion invariants.

## Requirements

### Requirement: Prevent recursion and bound collector trace sampling
`telemetry-collector` SHALL NOT declare a `TELEMETRY` service binding, wrap handlers with `withTelemetry`, or target `telemetry.rawkode.tools` in observability destinations. Its `wrangler.jsonc` SHALL set `observability.logs` (`enabled: true`, `persist: true`, `invocation_logs: false`, `destinations: []`), `observability.traces` (`enabled: true`, `persist: true`, `head_sampling_rate: 0.05`, `destinations: []`), and `observability.issues` (`enabled: true`).

#### Scenario: Collector config checked in automated tests
- **WHEN** `test/e2e.mjs` inspects `telemetry-collector/wrangler.jsonc`
- **THEN** it confirms no `TELEMETRY` binding exists, `observability.logs.enabled`, `observability.traces.enabled`, and `observability.issues.enabled` are `true`, `invocation_logs` is `false`, `head_sampling_rate` is `<= 0.05`, and no destination points to `telemetry.rawkode.tools`

### Requirement: Emit PII-free structured diagnostics
Every handled request and internal failure SHALL emit a structured JSON log record containing `surface`, `signal`, `project`, `status`, `reason`, `rows`, `dropped`, and `duration_ms`. All `401` and `403` rejections SHALL log `project: "unknown"` (never untrusted caller `service.name` or `:id`). Logs SHALL NOT contain bodies, auth headers, tokens, public keys, cookies, or raw client IPs.

#### Scenario: Rejected request with secret headers, untrusted project, and PII
- **WHEN** a request carrying a secret token, cookie, email, raw client IP, and untrusted `service.name` fails with `401` or `403`
- **THEN** captured structured diagnostic logs record `project: "unknown"`, status, and reason code, and contain none of the token, cookie, email, raw client IP, or untrusted name

### Requirement: Expose hardened minimal readiness probe
The public handler SHALL expose `GET /status` (`Content-Type: application/json`, `Cache-Control: no-store`), returning `200 {"status":"ok"}` when the 5 core bindings (`ERRORS`, `LOGS`, `METRICS`, `SPANS`, `QUOTA`), public quotas and `IP_HASH_SALT` (when `PUBLIC_PROJECTS` is non-empty), and valid `CF_OTLP_TOKENS` JSON (when `CF_WORKER_PROJECTS` is non-empty) are configured, or `503 {"status":"degraded"}` otherwise. Non-`GET` returns `405`.

#### Scenario: Missing required binding or invalid conditional secret
- **WHEN** `GET /status` is requested with a missing core binding, with non-empty `PUBLIC_PROJECTS` and unbound `PUBLIC_IP_GLOBAL_QUOTA` or empty `IP_HASH_SALT`, or with non-empty `CF_WORKER_PROJECTS` and invalid `CF_OTLP_TOKENS` JSON
- **THEN** it returns `503` with `{"status":"degraded"}`, `Cache-Control: no-store`, and no binding name or secret detail

#### Scenario: Healthy readiness probe across rollout phases
- **WHEN** a monitor requests `GET /status` while the 5 core bindings are present and `PUBLIC_PROJECTS` is empty (Phases 2-3), or while all conditional public/CF bindings and secrets are valid (Phases 4-5)
- **THEN** it returns `200` with `{"status":"ok"}` and `Cache-Control: no-store`

### Requirement: Alert independently of Basin
Production alerting SHALL combine Cloudflare Workers Issues/Log alerts (uncaught exceptions, `503` spikes, `401`/`429` spikes) with a standalone scheduled Tartan monitor project `tools/telemetry-collector-monitor/` (no `flake.nix`, plain `bun monitor.ts`) querying `GET https://telemetry.rawkode.tools/status` (added to `tartan.cue` `environments.monitoring.hosts`), plus existing `scheduleIssues: true` on `summaries` and `retention`.

#### Scenario: Collector outage while Basin pipelines are degraded
- **WHEN** pipeline writes fail repeatedly and `503` counts spike or `/status` returns `503`
- **THEN** Cloudflare alerts and the standalone Tartan monitor open alerts without writing to Basin
