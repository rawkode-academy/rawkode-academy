## ADDED Requirements

### Requirement: Prove Worker error delivery end-to-end first
The project SHALL prove a real thrown exception from `star-catcher` reaches `telemetry.errors` before widening public ingress. Verification SHALL run in local `workerd` (`test/e2e.mjs`) and in an ephemeral live `staging` probe using synthetic non-real PII markers, and SHALL remove the probe immediately after confirming the committed row.

#### Scenario: Real Star Catcher exception in workerd
- **WHEN** `test/e2e.mjs` triggers a thrown exception in the bundled `star-catcher` Worker with seeded fake PII
- **THEN** the collector stores one row in `rows.errors` with `project` equal to `star-catcher`, `handled` equal to `false`, and non-empty `frames`
- **AND** no seeded PII marker appears in any error or log row

#### Scenario: Ephemeral staging probe committed to Basin
- **WHEN** an operator triggers the temporary `environment = "staging"` probe on `star-catcher` and waits for the Basin sink roll
- **THEN** `telemetry.errors` contains the matching `event_id` with zero seeded PII, stream HTTP endpoints remain disabled, and the probe is removed and recorded in issue `#1`

### Requirement: Accept OIDC-authenticated error envelopes
The public handler SHALL accept `POST /api/1/envelope/` (optional trailing slash) with an `Authorization: Bearer` OIDC JWT matching an `OTLP_ISSUERS` entry whose `signals` explicitly includes `"errors"`. It SHALL accept `identity` or `gzip` up to 256 KiB compressed and unpacked, at most 1 event and 50 frames, enforce `oidc-errors:<project>` quota, forbid `3xx` redirects, drop `log` items, and return `202` with `{"id":"<event_id>"}`.

#### Scenario: Valid external service error with trace correlation
- **WHEN** Tartan submits a gzipped Sentry envelope with a valid ES256 JWT (`aud: "https://telemetry.rawkode.tools"`, `"errors"` in `signals`), `contexts.service.name`, `contexts.trace.trace_id`, `contexts.trace.span_id`, `environment: "staging"`, `platform: "rust"`, and a validated `fingerprint` array
- **THEN** the collector responds `202` with `{"id":"<event_id>"}`
- **AND** the stored `telemetry.errors` row carries the issuer's `project`, `service`, `platform`, `environment`, lowercase `trace_id` and `span_id`, and a `fingerprint` hashed from `project` and the custom tokens

#### Scenario: OIDC issuer lacks errors permission
- **WHEN** a valid `OTLP_ISSUERS` JWT whose `signals` omits `"errors"` posts to `/api/1/envelope/`
- **THEN** the collector returns `403` before reading the request body and writes no row

#### Scenario: Invalid or expired OIDC token
- **WHEN** a caller posts to `/api/1/envelope/` with an invalid signature, unknown issuer, wrong audience, wrong subject, or expired JWT
- **THEN** the collector returns `401` before reading the request body and writes no row

#### Scenario: HTTP envelope contains only log items
- **WHEN** an authenticated OIDC caller posts a valid envelope containing only Sentry `log` items
- **THEN** the collector drops every `log` item, writes nothing to `telemetry.logs`, and returns `422`

#### Scenario: Retryable throttling or sink outage
- **WHEN** the `oidc-errors:<project>` quota is exhausted or the `ERRORS` pipeline binding is unavailable
- **THEN** the collector returns `429` or `503` with `Retry-After: 60` so the sender can retry with the same `event_id`

### Requirement: Accept public-key error envelopes
The public handler SHALL accept `POST /api/:id/envelope/` (optional trailing slash) with a non-secret key in `X-Sentry-Auth` (`sentry_key`) or `?sentry_key=` matching an active `PUBLIC_PROJECTS` entry whose `sentry_project_id` equals `:id` and whose `signals` includes `"errors"`. It SHALL cap compressed and unpacked bodies at 64 KiB, allow at most 1 event, 30 frames, and 5 dropped items, drop `log` items, and ignore caller `fingerprint`.

#### Scenario: Valid installed app error report
- **WHEN** a desktop or CLI app posts a 12 KiB Sentry envelope to `/api/2/envelope/` with an active non-browser key for project `2` and no `Origin` header
- **THEN** the collector ignores any caller `fingerprint`, scrubs and allowlists the event, writes one `telemetry.errors` row with the configured `project`, and returns `202`

#### Scenario: Revoked key or mismatched project ID
- **WHEN** a caller presents a revoked or unknown key, or posts a key for project `2` to `/api/3/envelope/`
- **THEN** the collector refuses with `401` (unknown/revoked key) or `403` (mismatched `:id`) before reading the body and writes no row

#### Scenario: Oversized or gzip bomb public report
- **WHEN** a public-key caller sends a payload exceeding 64 KiB compressed or unpacked (including a small gzip stream expanding past 64 KiB)
- **THEN** the collector refuses with `413` and writes no row

### Requirement: Enforce public-key quotas and browser CORS
Before reading the body of a public-key error request, the collector SHALL enforce `PUBLIC_IP_QUOTA` (keyed by salted IP hash, project, and signal) and `PUBLIC_PROJECT_QUOTA`. For `allow_browser: true` projects it SHALL enforce an exact-match `Origin` allowlist and answer valid `OPTIONS` preflights with `204`; for `allow_browser: false` projects it SHALL reject any request carrying `Origin` with `403`.

#### Scenario: Valid browser CORS preflight and report
- **WHEN** a browser sends an `OPTIONS` preflight followed by a `POST` to `/api/3/envelope/` with an exact allowed `Origin` and an active browser key
- **THEN** the collector answers `OPTIONS` with `204` echoing that exact `Origin` (never `*`) and accepts the `POST` with `202`

#### Scenario: Disallowed Origin or non-browser key with Origin
- **WHEN** a caller sends a disallowed `Origin`, or sends any `Origin` header with an `allow_browser: false` key
- **THEN** the collector returns `403` before reading the body and writes no row

#### Scenario: Rate-limited public caller
- **WHEN** a public-key caller exceeds `PUBLIC_IP_QUOTA` or `PUBLIC_PROJECT_QUOTA`
- **THEN** the collector returns `429` with `Retry-After: 60` before reading the body and writes no row

### Requirement: Enforce error row allowlist and zero-PII invariants
Every `ErrorRow` SHALL be rebuilt from an explicit allowlist: `event_id`, `project`, `environment`, `release`, `platform`, `level`, `handled`, `occurred_at`, `received_at`, `exception_type`, `exception_value`, `fingerprint`, `trace_id`, `span_id`, `service`, `method`, `url_path`, and `frames`. The collector SHALL reject all-zero `event_id`, `trace_id`, and `span_id`, and apply double scrubbing (`scrubText`, `templatePath`, `safeAttributes`).

#### Scenario: Forged envelope with seeded PII and extra fields
- **WHEN** a forged envelope includes extra top-level properties, `user`, `cookies`, `headers`, `tags`, `extra`, `breadcrumbs`, frame `vars`, source context lines, seeded emails, IPv4/IPv6 addresses, JWTs, bearer/API tokens, and URL queries
- **THEN** no unlisted key survives, no seeded PII reaches the stored row or diagnostic logs, `url_path` contains only a templated path, and invalid `event_id`, `trace_id`, or `span_id` values are dropped or cleared

#### Scenario: Redelivery and deduplication stability
- **WHEN** the same error event is retried with the same 32-hex `event_id`
- **THEN** both stored rows share the identical lowercase `event_id` so downstream queries deduplicate on `event_id`

#### Scenario: Credential-free verification of error invariants
- **WHEN** CI runs unit, fuzz, property-based, and `workerd` acceptance tests without production credentials
- **THEN** allowlist, deduplication, path templating, and zero-PII invariants pass across binding, OIDC, and public-key error paths
