## Why

Every project is being wired to report errors through Sentry envelopes and traces through OpenTelemetry into Basin, as tracked in [rawkode-tools-telemetry-collector #1](https://code.rawkode.dev/rawkode-academy/monorepo/-/p/rawkode-tools-telemetry-collector/issues/1). On `main` (`edd17489139914f234c1d81364373524cc1f58e7`), the collector cannot accept errors or traces from all project classes yet:

- Sentry envelopes are accepted only on the private `Ingest` service binding (`src/index.ts`, `src/collector.ts`), so external OIDC services (Tartan, `rawkode.cloud`), installed apps (`cuenv`, desktop, mobile, CLI), and browsers have no way to report an error.
- `telemetry.errors` has not been proven end-to-end with a real exception from Star Catcher (empty as of 28 December 2026 because `projects/rawkode.tools/star-catcher/src/index.ts` catches non-2xx responses and calls `console.error` instead of throwing). `src/rows.ts` also hardcodes `platform: "javascript"` and lacks `span_id` and `service` columns required for service error-to-span correlation in `tartan/monorepo` PR `#118`.
- OTLP accepts `application/json` only (`src/collector.ts`) and requires an `OTLP_ISSUERS` OIDC JWT (`src/auth.ts`). This blocks `cuenv` (`crates/cuenv/src/otel.rs`, `opentelemetry-otlp 0.33.1`, `http/protobuf` only) and installed or browser apps that have no workload identity issuer.
- Worker tracing is off: `packages/worker-telemetry/src/index.ts` sets `tracesSampleRate: 0`, which also prevents `@sentry/cloudflare` from inheriting Cloudflare's native invocation `trace_id`.
- `telemetry-collector` has no independent self-observability alerts or readiness probe, and stack frames from bundled JavaScript or stripped native/Rust binaries are stored raw without a symbolication workflow.

This is a **Gate 1 — OpenSpec only** pull request. It defines the contracts, threat model, limits, Basin schema implications, and verification plan without modifying runtime code, Wrangler configs, or infrastructure. Approving this pull request approves the recommended defaults for all 7 design choices in [design.md](design.md) unless review overrides them.

## What Changes

- **Worker error proof first:** Prove Star Catcher's error delivery end-to-end in `workerd` and in an ephemeral `environment = "staging"` live probe landing in `telemetry.errors` before widening public ingress.
- **Worker traces via Cloudflare native OTLP export:** Configure Cloudflare Workers Observability OTLP/JSON export (`basin-traces`, `persist: false`, static `X-CF-Telemetry-Token` header with dual-secret rotation, explicit `CF_WORKER_PROJECTS` allowlist) and omit `tracesSampleRate` / `tracesSampler` in `packages/worker-telemetry` so Sentry errors inherit Cloudflare's native `trace_id`.
- **Public-key intake for installed apps and browsers:** Add `PUBLIC_PROJECTS` revocable, explicitly non-secret keys for `POST /api/:id/envelope/` (errors only) and `POST /v1/traces` (spans only), with layered per-IP and per-project rate limits, tight compressed and unpacked body limits, exact-origin browser CORS, strict allowlist row rebuilding, and double scrubbing.
- **Bounded OTLP protobuf support:** Decode `application/x-protobuf` alongside `application/json` (identity and gzip) on `/v1/traces` (all OTLP auth modes) and `/v1/metrics` (OIDC only) using a static, zero-`eval`, bounded pure-TypeScript decoder so `cuenv` and standard OTel SDKs work unchanged.
- **External OIDC error intake (`tartan#118`):** Accept Sentry error envelopes on `POST /api/1/envelope/` using existing `OTLP_ISSUERS` OIDC JWTs (gated by explicit per-issuer `signals` opt-in including `"errors"`), adding `span_id` and `service` to `telemetry.errors`, allowlisting `platform`, and accepting validated custom `fingerprint` tokens from authenticated callers. Keep `/v1/logs` returning `404` and drop HTTP Sentry `log` items.
- **Independent collector self-observability:** Report collector failures through Cloudflare Workers Logs, Workers Traces (`persist: true`, `destinations: []`), and Workers Issues/Log alerts with zero self-dependency, emit structured PII-free diagnostic logs, and expose a minimal `GET /status` readiness probe monitored by Tartan.
- **Privacy-safe stack symbolication:** Store `sourcesContent`-stripped JS/TS source maps and split native/Rust symbol tables in a dedicated private R2 bucket (`rawkode-telemetry-symbols`, 180-day lifecycle, separate from `rawkode-analytics`), preserve bounded `debug_id` and `instruction_addr` fields inside `frames`, and resolve traces at read time via `tools/symbolicate`.

## Recommended Decisions (Issue #1 Design Choices)

| # | Design Choice | Recommended Default | Key Trade-Off for Owner Review |
| --- | --- | --- | --- |
| 1 | Worker error proof first | Prove Star Catcher end-to-end in `workerd` and an ephemeral `staging` probe into `telemetry.errors`, verify zero PII, remove probe, and record evidence before widening ingress. | Running the probe before evolving `telemetry.errors` triggers the Basin sink immutability constraint once when adding `span_id` and `service` later. Alternative: evolve the schema first. |
| 2 | Worker traces and sampling | Cloudflare native Workers Observability OTLP/JSON export (`basin-traces`, `persist: false`, `X-CF-Telemetry-Token`, `CF_WORKER_PROJECTS`) + omit `tracesSampleRate`/`tracesSampler` in `@rawkodeacademy/worker-telemetry`. Default `head_sampling_rate`: `0.1` HTTP, `1.0` cron/staging, `0.01`-`0.05` high-traffic edge. | Requires one static secret header (Cloudflare OTLP destinations lack OIDC), incurs Workers Traces billing, and must confirm same-account Worker destination handshake. Fallback: Sentry SDK `transaction` items over `TELEMETRY` (`tracesSampleRate: 0.1`). |
| 3 | Public intake (apps and browsers) | Per-project revocable non-secret keys (`PUBLIC_PROJECTS`) for errors and traces only (never metrics/logs), per-IP (`PUBLIC_IP_QUOTA`) and per-project (`PUBLIC_PROJECT_QUOTA`) rate limits, tight size caps (64 KiB errors; 128 KiB compressed / 256 KiB unpacked traces), exact-origin CORS, allowlist + double scrubbing. | Workers `ratelimits` bindings are per-colocation and eventually consistent; pair with Cloudflare WAF rate limiting. Alternative: Durable Object global rate limiter (adds cost, latency, and stateful failure mode). |
| 4 | OTLP wire format | Accept both `application/json` and `application/x-protobuf` (identity and gzip) via a static, zero-`eval`, bounded pure-TypeScript decoder (max depth 16, strict bounds, `BigInt` nanos). | Adds ~250-400 LOC of binary parser and fuzz corpus to maintain vs. forcing `cuenv` (`http/protobuf` only) and future Rust/Go/mobile SDKs off default transports. |
| 5 | External OIDC services (errors/logs) | Accept errors on `POST /api/1/envelope/` with `OTLP_ISSUERS` OIDC JWTs and explicit `"errors"` opt-in (aligned with `tartan#118`). Keep `/v1/logs` (`404`) and HTTP Sentry `log` items refused/dropped. | External services wanting 7-day Basin logs later will need a separate opt-in proposal with volume caps and PII review. |
| 6 | Collector self-observability | Cloudflare Workers Logs/Traces (`persist: true`, `destinations: []`) + Workers Issues/Log alerts + minimal `GET /status` probe monitored by Tartan + existing `scheduleIssues: true` on `summaries`/`retention`. Zero self-binding. | Alternative: a separate Tail Worker pushing to a webhook or third-party Sentry SaaS, adding another Worker and external dependency. |
| 7 | Source maps and debug symbols | Read-time symbolication CLI (`tools/symbolicate`) backed by a dedicated private R2 bucket (`rawkode-telemetry-symbols`, 180-day lifecycle, `sourcesContent` stripped, `--remap-path-prefix` native tables), keyed by `debug_id`. Workers also set `upload_source_maps: true` for Cloudflare native logs. | Frames remain raw in Iceberg until viewed through `tools/symbolicate`; un-fingerprinted errors group by type and masked message. Async batch enrichment can layer onto the same R2 layout later. |

## Capabilities

### New Capabilities

- [`error-intake`](specs/error-intake/spec.md) — End-to-end Worker error proof, external OIDC error intake aligned with `tartan#118`, and public-key error intake for installed apps and browsers with strict limits, CORS, allowlisting, and scrubbing.
- [`trace-and-otlp-intake`](specs/trace-and-otlp-intake/spec.md) — Bounded OTLP JSON and protobuf intake across OIDC services, Cloudflare Workers native OTLP export, and public-key installed/browser apps, plus explicit OTLP log refusal.
- [`collector-self-observability`](specs/collector-self-observability/spec.md) — Independent failure reporting, `/status` readiness probe, structured diagnostics, and anti-recursion invariants for the collector itself.
- [`stack-symbolication`](specs/stack-symbolication/spec.md) — Privacy-safe source map and native debug symbol upload, storage, and read-time resolution for JS/TS and stripped Rust/native frames.

## Overlap and Cross-Repo Alignment

- **`rawkode-academy/monorepo` PR `#289` (`docs/openspec-tooling-telemetry`):** PR `#289` snapshots `main` at `adb70e3fe` under `openspec/changes/describe-telemetry-reception/` (`telemetry-reception`, `telemetry-catalog-jobs`). This change sits cleanly on `main` (`edd174891`) with non-colliding change and capability names, avoiding merge conflicts in either merge order. Once `#289` is archived into `openspec/specs/`, the wider routing, auth, protobuf, and limit contracts in this change supersede `#289`'s baseline constraints (binding-only `/api/1/envelope/`, JSON-only OTLP, OIDC-only `/v1/traces`).
- **`tartan/monorepo` PR `#118` (`docs/handled-service-errors`):** Aligns directly on HTTPS method and path (`POST /api/1/envelope/`), envelope version and size limits, OIDC workload identity and audience (`https://telemetry.rawkode.tools`), `project` / `environment` / `service` / `platform` / `trace_id` / `span_id` / `frames` mapping, authenticated custom `fingerprint`, `event_id` deduplication, `202` acknowledgement, `429`/`503` retry guidance vs. permanent `4xx`, and no `3xx` redirects.
- **`cuenv/monorepo` (`crates/cuenv/src/otel.rs`):** Supports `cuenv`'s `opentelemetry-otlp 0.33.1` exporter (`http/protobuf` only, `OTEL_EXPORTER_OTLP_HEADERS`) with zero exporter rewrite.

## Not Part of This

- Accepting OTLP `/v1/logs` or HTTP Sentry `log` items from external services, installed apps, or browsers.
- Accepting OTLP `/v1/metrics` from public-key callers (installed apps or browsers).
- Changing retention windows (errors 180d, logs 7d, metrics 90d, spans 14d, daily summaries 5y) or altering `metric-summaries` / `metric-retention` behavior.
- Building a web UI, dashboard, issue tracker, or synchronous inline Worker symbolicator.
- Modifying runtime code, Wrangler configs, `README.md`, or Basin infrastructure in this Gate 1 pull request.

## Impact

- **Gate 1 (this PR):** OpenSpec files under `projects/rawkode.tools/telemetry-collector/openspec/changes/multi-project-telemetry/` only.
- **Gate 2 (implementation PRs):**
  - `projects/rawkode.tools/telemetry-collector/`: `src/`, `test/`, `tools/symbolicate/`, `wrangler.jsonc`, `env.cue`, `README.md`.
  - `packages/worker-telemetry/`: `src/index.ts`, `src/scrub.ts` (omit `tracesSampleRate`, align scrubbing/frame metadata if needed).
  - `projects/rawkode.tools/observability-collector/`: `basin/telemetry_errors.sql`, `infrastructure.cue` (`telemetry.errors` schema evolution and dedicated private `rawkode-telemetry-symbols` R2 bucket).
  - `projects/rawkode.tools/star-catcher/`: ephemeral staging error probe (removed immediately after proof), `basin-traces` destination, `upload_source_maps: true`.
  - Cloudflare account configuration: `basin-traces` OTLP destination, Workers Issues/Log alerts, WAF rate-limiting rule on `telemetry.rawkode.tools`, and Infisical dual secrets for `X-CF-Telemetry-Token` and symbol uploads.
