## 1. End-to-end Worker error proof (Star Catcher first)

- [ ] 1.1 Extend `test/e2e.mjs` to trigger a real thrown exception in `star-catcher` and assert one scrubbed row lands in `rows.errors` with `project: "star-catcher"`, `handled: false`, non-empty `frames`, and zero seeded PII.
- [ ] 1.2 Execute an ephemeral live `environment = "staging"` error probe from `star-catcher` with synthetic non-real PII markers, wait for the Basin sink roll (up to 5 minutes), confirm the committed row and zero PII in `telemetry.errors` and `telemetry.logs`, verify stream HTTP endpoints remain disabled, remove the probe immediately, and record sanitized evidence in issue `#1`.

## 2. Collector self-observability and Basin errors schema

- [ ] 2.1 Implement `GET /status` readiness probe (`200 {"status":"ok"}` / `503 {"status":"degraded"}`), structured PII-free diagnostic logging (`surface`, `signal`, `project`, `status`, `reason`, `rows`, `dropped`, `duration_ms`), and anti-recursion config assertions in `test/e2e.mjs` (no `TELEMETRY` binding, `observability.logs` and `observability.traces` enabled with `persist: true` and `destinations: []`).
- [ ] 2.2 Configure Cloudflare Workers Issues/Log alerts (uncaught exceptions, `503` spikes, `401`/`429` spikes) and a scheduled Tartan monitor on `GET /status`.
- [ ] 2.3 Update `ErrorRow` (`src/rows.ts`) and `projects/rawkode.tools/observability-collector/basin/telemetry_errors.sql` to add optional `span_id` and `service` (18 columns), allowlist `platform` instead of hardcoding `"javascript"`, normalize and reject all-zero IDs, and preserve bounded `debug_id` / `instruction_addr` inside `frames`. Evolve `telemetry.errors` (verify PyIceberg `add_column` + pipeline replace, or cleanly recreate the staging-only table before production error senders connect).

## 3. External OIDC error intake (aligned with tartan#118)

- [ ] 3.1 Add explicit per-issuer `signals` allowlist to `OTLP_ISSUERS` (`src/auth.ts`, `wrangler.jsonc`, defaulting existing entries to `["metrics", "traces"]`) and expose `POST /api/1/envelope/` on the public router for OIDC callers (`"errors"` required, `log` items dropped, 256 KiB compressed/unpacked gzip-safe read, `oidc-errors:<project>` quota, `202 {"id":"<event_id>"}`, `429`/`503` with `Retry-After: 60`, no `3xx` redirects).
- [ ] 3.2 Accept validated custom `fingerprint` arrays for authenticated callers (OIDC and Worker binding), `contexts.service.name`, `contexts.trace.span_id`, and `rehearsal`/`staging` environments; verify `tartan#118` `(trace_id, span_id)` error-to-span join in `test/e2e.mjs`.

## 4. OTLP protobuf decoder and public-key intake

- [ ] 4.1 Harden `read()` (`src/envelope.ts`) with streaming compressed-byte and unpacked-byte caps and incremental chunk accumulation to stop gzip bombs and eager 4 MiB allocations.
- [ ] 4.2 Implement static, zero-`eval`, bounded OTLP protobuf decoder (`src/otlp-proto.ts`, max nesting depth 16, wire types `0`/`1`/`2`/`5` only, `BigInt` timestamps, lowercase hex IDs, unknown-field skip) feeding `spanRows()` and `metricRows()`, returning empty `application/x-protobuf` body on `200`, verified against `cuenv`-shaped protobuf fixtures.
- [ ] 4.3 Add `PUBLIC_PROJECTS` config (`wrangler.jsonc`), `PUBLIC_IP_QUOTA` (`namespace_id: "20260102"`) and `PUBLIC_PROJECT_QUOTA` (`namespace_id: "20260103"`) bindings, `IP_HASH_SALT` secret, public-key auth (`X-Sentry-Auth` / `?sentry_key=` on `/api/:id/envelope/`, `X-Telemetry-Key` on `/v1/traces`), exact-origin browser CORS (`204` preflight, `403` on non-browser `Origin`), mutually exclusive non-fallback auth checks, tight public caps (64 KiB errors; 128 KiB compressed / 256 KiB unpacked traces; 64 spans), caller `fingerprint` ignored, and `service.instance.id` / `user_agent.original` dropped.
- [ ] 4.4 Add a Cloudflare WAF rate-limiting rule on `telemetry.rawkode.tools` as global defense-in-depth over per-colo Workers rate limits.

## 5. Worker traces via Cloudflare native OTLP export

- [ ] 5.1 Add `X-CF-Telemetry-Token` constant-time auth (dual-secret rotation via Infisical) and `CF_WORKER_PROJECTS` allowlist to `POST /v1/traces`, plus Cloudflare span attribute scrubbing/templating (drop `url.full`, `http.url`, `url.query`, `http.target`, `client.address`, `network.peer.address`, `net.peer.ip`, `http.client_ip`, `cloudflare.connecting_ip`; template `url.path` and `http.route`).
- [ ] 5.2 Update `packages/worker-telemetry/src/index.ts` to omit `tracesSampleRate` and `tracesSampler` so `@sentry/cloudflare` inherits Cloudflare's invocation `trace_id`.
- [ ] 5.3 Provision the `basin-traces` Cloudflare Workers Observability OTLP destination (`https://telemetry.rawkode.tools/v1/traces`), confirm same-account delivery handshake, and enable on `star-catcher` first (`head_sampling_rate: 1.0`, `persist: false`). Document fallback to Sentry SDK `transaction` items over `TELEMETRY` (`tracesSampleRate: 0.1`) if same-account export is blocked.

## 6. Source maps and native debug symbols

- [ ] 6.1 Provision dedicated private R2 bucket `rawkode-telemetry-symbols` (180-day object lifecycle, write-scoped CI token in Infisical) in `projects/rawkode.tools/observability-collector/infrastructure.cue`, keeping `rawkode-analytics` free of R2 lifecycle rules.
- [ ] 6.2 Implement CI symbol upload helper (stripping `sourcesContent` from JS/TS source maps, uploading `debug_id`-keyed `.map.gz` and `--remap-path-prefix` native `.sym.gz` tables) and enable `upload_source_maps: true` on Workers.
- [ ] 6.3 Implement read-time symbolication CLI (`tools/symbolicate`) resolving JS/TS and native frames from `rawkode-telemetry-symbols` with graceful `unresolved` fallback when symbols are missing.

## 7. Security, fuzz, property-based, and acceptance test suites

- [ ] 7.1 Add unit tests covering all 4 auth modes, non-fallback and conflicting header rejection, key rotation/revocation, OTLP JSON & protobuf decoding, dual rate limits, compressed/unpacked limits, CORS/Origin enforcement, custom vs. derived fingerprinting, `/status`, and `tools/symbolicate`.
- [ ] 7.2 Add deterministic-corpus and randomized fuzz tests for Sentry envelope framing, OTLP JSON & protobuf binary decoders (deep nesting, bad/deprecated wire types, 11-byte varints, truncated buffers, huge lengths, zero IDs), gzip bomb guards, and `scrubText` / `templatePath` / `safeAttributes` (with ReDoS latency bounds).
- [ ] 7.3 Add property-based tests proving strict row allowlist invariants, deduplication idempotency (`event_id`, `log_id`, `point_id`, `trace_id`+`span_id`), URL path templating invariants, and zero-PII invariants across seeded emails, IPv4/IPv6, JWTs, bearer/API tokens, cookies, and passwords on all surfaces.
- [ ] 7.4 Add executable acceptance tests in `workerd` (`test/e2e.mjs`) and disposable SQLite PyIceberg catalogs (`basin/`) proving errors and spans from all 3 sender classes (Worker, installed app/browser via public key, external OIDC service), forged/oversized/rate-limited/revoked/CORS/logs refusal paths, and zero seeded PII without production credentials.

## 8. Documentation and full verification

- [ ] 8.1 Update `projects/rawkode.tools/telemetry-collector/README.md` with the updated `telemetry.errors` schema (`span_id`, `service`, `platform`), connection and verification guides for every project kind (Worker, installed app/CLI, browser, external OIDC service), public-key revocation, collector self-observability, source map/debug symbol upload and symbolication, and retention/R2 bucket policies (including `rawkode-telemetry-symbols` 180-day expiry and no lifecycle rule on `rawkode-analytics`).
- [ ] 8.2 Run `bun run test` (including `packages/worker-telemetry` scrub tests, unit, fuzz, property-based, and `workerd` `test/e2e.mjs`), `python3 basin/test_retention.py`, and `python3 basin/test_summarise.py`.
