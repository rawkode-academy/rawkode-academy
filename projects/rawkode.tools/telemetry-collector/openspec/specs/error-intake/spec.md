# error-intake Specification

## Purpose

19-column telemetry.errors intake across Cloudflare Workers (private binding), external OIDC services (dedicated sub), and installed or browser apps (public keys), with CORS, rate-limit quotas, allowlisting, and double scrubbing.

## Requirements

### Requirement: Evolve schema and prove Star Catcher errors first
`basin/telemetry_errors.sql` and `src/rows.ts` SHALL evolve to the 19-column schema (`span_id`, `service`, nullable `http_status`) before the first live staging probe while `telemetry.errors` is empty/uncreated. Verification SHALL run in local `workerd` (via stubbed invalid JSON or network rejection in unmodified `star-catcher`) and in an ephemeral live `staging` probe removed immediately after proof.

#### Scenario: Unmodified Star Catcher exception in workerd
- **WHEN** `test/e2e.mjs` stubs `outboundService` to return invalid JSON or reject fetch for `star-catcher` with seeded fake PII
- **THEN** unmodified `star-catcher` throws an uncaught exception and the collector stores one 19-column row in `rows.errors` with `project: "star-catcher"`, `handled: false`, and non-empty `frames`
- **AND** no seeded PII marker appears in any error row, log row, or captured diagnostic log

#### Scenario: Ephemeral staging probe creates 19-column table
- **WHEN** an operator triggers the temporary `environment = "staging"` probe on `star-catcher` after deploying the 19-column schema and waits for the Basin sink roll
- **THEN** `telemetry.errors` is created with all 19 columns containing the matching `event_id` and zero seeded PII, stream HTTP endpoints remain disabled, and the probe is removed and recorded in issue `#1`

### Requirement: Accept OIDC-authenticated error envelopes
The public handler SHALL accept `POST /api/1/envelope/` (optional trailing slash) only with a dedicated OIDC `sub` (separate from OTLP subjects) matching an `OTLP_ISSUERS` entry whose `signals` explicitly includes `"errors"`. It SHALL accept `application/x-sentry-envelope`, `text/plain`, or absent `Content-Type`, and `identity` or `gzip` up to 256 KiB compressed/unpacked, drop `log` items, forbid `3xx` redirects, and return `202` JSON `{"id":"<event_id>"}`.

#### Scenario: Valid external service error with trace correlation and status
- **WHEN** Tartan submits a gzipped Sentry envelope using its dedicated `tartan-errors` ES256 JWT (`aud: "https://telemetry.rawkode.tools"`, `signals: ["errors"]`), `contexts.service.name`, `contexts.response.status_code: 502`, `contexts.trace.trace_id`, `contexts.trace.span_id`, `environment: "staging"`, `platform: "rust"`, and a non-empty `fingerprint` array
- **THEN** the collector responds `202` with `content-type: application/json` and `{"id":"<event_id>"}`
- **AND** the stored row carries `project: "tartan"`, `service`, `platform: "rust"`, `http_status: "502"` (cast to Iceberg `INT` `502` by `telemetry_errors.sql`), `environment`, lowercase `trace_id`/`span_id`, and a `fingerprint` hashed from `project` and the custom tokens

#### Scenario: Event ID precedence, UUID normalization, and empty fingerprint
- **WHEN** an `event` item carries a 36-char dashed UUID `event_id` in the envelope header and payload with `fingerprint: []`
- **THEN** the collector normalizes `event_id` to lowercase 32-hex and falls back to derived grouping instead of hashing an empty custom fingerprint
- **AND** differing valid IDs, or a valid header paired with a present-but-malformed payload `event_id` (or vice versa), return `400`, while neither side valid returns `422` (private `Ingest` log-only envelopes are unaffected)

#### Scenario: OTLP subject, invalid JWT, log-only body, or outage
- **WHEN** a `tartan-telemetry` OTLP JWT lacking `"errors"`, an invalid/expired JWT, a log-only envelope, or a request during `oidc-errors:<project>` exhaustion or sink outage hits `POST /api/1/envelope/`
- **THEN** the collector returns `403`, `401`, `422`, or `429`/`503` with `Retry-After: 60` respectively and writes no row

### Requirement: Accept public-key error envelopes
The public handler SHALL accept `POST /api/:id/envelope/` (`:id` matching `^(?:[2-9]|[1-9]\d+)$`; `"1"` reserved; others `404`) with a 32-char lowercase alphanumeric key (`^[a-z0-9]{32}$`) in `X-Sentry-Auth` or `?sentry_key=` for an active `PUBLIC_PROJECTS` entry (`"errors"` signal). It SHALL accept Sentry envelope media types, cap at 64 KiB, 30 frames, and 5 dropped items, drop `log` items, and ignore caller `fingerprint`.

#### Scenario: Valid installed app error report
- **WHEN** a desktop or CLI app posts a 12 KiB `application/x-sentry-envelope` or `text/plain` envelope to `/api/2/envelope/` with an active non-browser key for project `2` and no `Origin` header
- **THEN** the collector ignores caller `fingerprint`, scrubs and allowlists the event, writes one row with the configured `project`, and returns `202` with `content-type: application/json`

#### Scenario: Reserved ID, conflicting auth, duplicate key, or oversized body
- **WHEN** a caller sends a public key to `/api/1/envelope/`, mixes `Authorization: Bearer` with `X-Sentry-Auth`/`?sentry_key=`, supplies duplicate/conflicting `sentry_key` values, uses a revoked key, mismatches `:id`, or sends >64 KiB (including gzip bomb)
- **THEN** the collector returns `401` (reserved/conflict/duplicate/revoked), `403` (mismatched `:id`), or `413` (oversized/bomb) and writes no row

### Requirement: Enforce public-key quotas and browser CORS
Before reading the body, public-key error intake SHALL enforce `PUBLIC_IP_QUOTA`, `PUBLIC_IP_GLOBAL_QUOTA`, and `PUBLIC_PROJECT_QUOTA` (`503` if `IP_HASH_SALT` absent; `403` if `cf-connecting-ip` absent). `PUBLIC_PROJECTS` labels SHALL NOT overlap trusted senders. Unauthenticated `OPTIONS /api/:id/envelope/` SHALL echo exact allowed `Origin` (`204`), and browser `POST` responses SHALL echo `Access-Control-Allow-Origin` and `Vary: Origin`.

#### Scenario: Unauthenticated browser CORS preflight and POST
- **WHEN** a browser sends an unauthenticated `OPTIONS` preflight (no `X-Sentry-Auth`) followed by a `POST` to `/api/3/envelope/` with an exact allowed `Origin`
- **THEN** `OPTIONS` returns `204` with `Access-Control-Allow-Origin` equal to that exact `Origin`, `Vary: Origin`, `Access-Control-Allow-Methods: POST, OPTIONS`, `Access-Control-Allow-Headers: Content-Type, Content-Encoding, X-Telemetry-Key, X-Sentry-Auth`, and `Access-Control-Max-Age: 600`
- **AND** the `POST` response (`202` or `4xx`) echoes `Access-Control-Allow-Origin` and `Vary: Origin`

#### Scenario: Missing salt/IP, disallowed Origin, or rate-limit hit
- **WHEN** `IP_HASH_SALT` is absent, `cf-connecting-ip` is missing, `Origin` is disallowed (or present on a non-browser key), or any of the three public quotas is exhausted
- **THEN** the collector refuses before reading the body with `503`, `403`, `403`, or `429` (`Retry-After: 60`) respectively

### Requirement: Enforce 19-column allowlist, safe symbols, and zero-PII
Every `ErrorRow` SHALL contain only the 19 allowlisted columns: `event_id`, `project`, `environment`, `release`, `platform`, `level`, `handled`, `occurred_at`, `received_at`, `exception_type`, `exception_value`, `fingerprint`, `trace_id`, `span_id`, `service`, `http_status`, `method`, `url_path`, and `frames`. `release` SHALL match `^[A-Za-z0-9][A-Za-z0-9._@+-]{0,63}$` without `..`. `frames.fn` SHALL accept scrubbed printable ASCII up to 256 chars (no control chars).

#### Scenario: Rust trait/closure frames and forged PII payload
- **WHEN** an authenticated envelope contains `<tartan::Layer as tower::Service<Req>>::call`, `render::{{closure}}`, `async fetch`, `Object.<anonymous>`, `release: "cuenv@0.94.0+abc"`, plus forged extra fields, `user`, cookies, headers, `vars`, and seeded PII
- **THEN** all real Rust and JS frame names and the valid `release` survive scrubbed, no unlisted field or seeded PII reaches stored rows or diagnostic logs, and `release: ".."` falls back to `"unknown"`

#### Scenario: Redelivery, fuzz ReDoS ceiling, and property invariants
- **WHEN** CI runs unit, fuzz (`>= 1,000` mutations, `< 50 ms` ReDoS ceiling on 64 KiB adversarial input), `fast-check` (`>= 200` runs), and `workerd` acceptance tests without production credentials
- **THEN** `event_id` deduplication, strict 19-column allowlist, path templating, and zero-PII invariants pass across all error surfaces
