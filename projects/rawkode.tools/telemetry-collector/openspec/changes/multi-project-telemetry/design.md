## Context

On `main` (`edd17489139914f234c1d81364373524cc1f58e7`), `rawkode-tools-telemetry-collector` exposes two entrypoints (`src/index.ts`):

1. Named service binding `Ingest` (private, `props: { project }`) calling `ingest()` (`src/collector.ts`) for uncompressed `POST /api/1/envelope/` Sentry envelopes up to 256 KiB containing at most 1 error event and 200 log items. Rows are rebuilt field by field (`src/rows.ts`), double-scrubbed with `packages/worker-telemetry/src/scrub.ts`, and written to `ERRORS` and `LOGS` pipeline bindings.
2. Public default handler on `telemetry.rawkode.tools` (`workers_dev: false`, `preview_urls: false`) calling `ingestOtlp()` (`src/collector.ts`) for `POST /v1/metrics` and `POST /v1/traces` with `application/json` (identity or gzip, up to 4 MiB unpacked), authenticated exclusively via `OTLP_ISSUERS` OIDC JWTs (`src/auth.ts`, `aud: "https://telemetry.rawkode.tools"`, `ES256`/`RS256`, `maxTokenAge: 24h`, `clockTolerance: 30s`). `/v1/logs` returns `404`.

Basin streams, Iceberg sinks, pipelines, and catalog tokens live in `projects/rawkode.tools/observability-collector/infrastructure.cue` and `basin/telemetry_*.sql`. `telemetry.errors` currently stores 16 columns (missing `span_id` and `service`, hardcoding `platform: "javascript"`). `projects/rawkode.tools/star-catcher/src/index.ts` catches non-2xx GitHub API responses and logs `console.error`, so no real Worker exception has been confirmed in `telemetry.errors`.

```text
  Cloudflare Worker (withTelemetry, omit tracesSampleRate)
     ├── TELEMETRY service binding (props.project) ──► Ingest (private)
     └── CF Workers Observability OTLP/JSON ─────────► telemetry.rawkode.tools/v1/traces
         (X-CF-Telemetry-Token + CF_WORKER_PROJECTS)

  External OIDC Service (Tartan, rawkode.cloud)
     ├── Bearer OIDC JWT (signals: ["errors"]) ──────► telemetry.rawkode.tools/api/1/envelope/
     └── Bearer OIDC JWT (JSON or protobuf) ─────────► telemetry.rawkode.tools/v1/{metrics,traces}

  Installed App / CLI (cuenv, desktop, mobile) & Browser
     ├── X-Sentry-Auth / ?sentry_key= (public key) ──► telemetry.rawkode.tools/api/:id/envelope/ (errors only)
     └── X-Telemetry-Key (public key, JSON/proto) ───► telemetry.rawkode.tools/v1/traces (spans only)

                                    │
         Auth (no fallback) ─► Signal/Origin/CORS ─► Rate Limit ─► Streaming Cap ─► Decode
                                    │
                  Double Scrub (scrub.ts) ─► Field-by-Field Allowlist Row Builder
                                    │
              ERRORS / LOGS / METRICS / SPANS pipeline bindings ─► Basin Iceberg (telemetry.*)

  CI Uploads (sourcesContent stripped) ──► private R2: rawkode-telemetry-symbols (180d lifecycle)
  Engineers / Tools (read-time CLI)   ──► tools/symbolicate (reads telemetry.errors + R2 symbols)

  Self-Observability (NO self-binding, NO TELEMETRY, NO basin-traces):
     telemetry-collector ──► CF Workers Logs + Traces (persist: true, destinations: []) ──► CF Alerts
     Tartan monitor ───────► GET telemetry.rawkode.tools/status (200 ok / 503 degraded)
     Tartan scheduleIssues ► summaries (02:23 UTC) and retention (03:23 UTC) pipelines
```

## Open Decisions (Recommended Defaults & Owner Trade-Offs)

Each of the 7 design choices from issue `#1` has a concrete recommended default. The rest of this design and its delta specs assume these defaults unless review overrides them.

| Choice | Recommended Default | Why | Trade-Off / Alternative to Review |
| --- | --- | --- | --- |
| 1. Worker error proof first | Extend `test/e2e.mjs` to throw from real `star-catcher`, then run an ephemeral `environment = "staging"` live probe from `star-catcher` with synthetic non-real PII, verify committed row + zero PII in `telemetry.errors`, remove probe, and record evidence in issue `#1` before widening ingress. | Proves the live binding, pipeline, sink roll, and Iceberg commit end-to-end before adding public attack surface. | Adding `span_id` and `service` afterwards hits Basin sink immutability once. Alternative: evolve `telemetry_errors.sql` before running the staging probe. |
| 2. Worker traces & sampling | Use Cloudflare native Workers Observability OTLP/JSON export (`observability.traces.enabled: true`, `destinations: ["basin-traces"]`, `persist: false`) authenticated with `X-CF-Telemetry-Token` (dual-secret rotation) plus explicit `CF_WORKER_PROJECTS` allowlist. Omit `tracesSampleRate` and `tracesSampler` in `packages/worker-telemetry` so `@sentry/cloudflare` inherits Cloudflare's invocation `trace_id`. Default `head_sampling_rate`: `0.1` HTTP Workers, `1.0` low-frequency crons/staging, `0.01`-`0.05` high-traffic edge (`rawkode.link`, website). | Captures automatic platform spans (fetch, bindings, RPC) with zero Worker SDK tracing CPU overhead and native `trace_id` correlation with Sentry errors. | Cloudflare OTLP destinations lack OIDC, requiring one static secret header, and incur Workers Traces billing; same-account Worker custom-domain export must be confirmed during destination handshake. Fallback: Sentry SDK `transaction` items over `TELEMETRY` (`tracesSampleRate: 0.1`, ~60-line translator, zero static secret, full local `workerd` testability, misses platform spans). |
| 3. Public intake (installed apps & browsers) | Per-project revocable non-secret keys in `wrangler.jsonc` (`PUBLIC_PROJECTS`, multiple active keys for rotation and instant deploy-time revocation), admitting only `errors` (`/api/:id/envelope/`) and `traces` (`/v1/traces`) per `signals` (never metrics or logs), layered per-IP (`PUBLIC_IP_QUOTA`) and per-project (`PUBLIC_PROJECT_QUOTA`) rate limits, tight compressed/unpacked size caps, exact-origin browser CORS (`allow_browser: true`), `Origin` rejection on non-browser keys, strict allowlist, ignore caller `fingerprint`, drop `service.instance.id` and `user_agent.original`, double scrub. | Assumes every shipped client key is public and extractable; bounds blast radius per IP, per project, and per request while keeping client setup simple and revocation immediate. | Workers `ratelimits` bindings are per-colocation and eventually consistent; a distributed attack could exceed per-colo caps until Cloudflare WAF rate limiting or key revocation kicks in. Alternative: Durable Object global rate limiter (exact global counts, adds cost, latency, and stateful failure mode). |
| 4. OTLP wire format | Accept both `application/json` and `application/x-protobuf` (identity and gzip) on `/v1/traces` (all OTLP auth modes) and `/v1/metrics` (OIDC only), using a static, zero-`eval`, bounded pure-TypeScript protobuf decoder (max nesting depth 16, strict wire-type and bounds checks, `BigInt` 64-bit timestamps). Return empty `application/x-protobuf` body on `200` for protobuf requests and `{}` for JSON. | `cuenv` (`crates/cuenv/src/otel.rs`, `opentelemetry-otlp 0.33.1`) exports `http/protobuf` only and refuses other protocols; standard Rust/Go/mobile OTel SDKs default to `http/protobuf`. | Adds ~250-400 LOC of binary decoder plus fuzz corpus to maintain in `telemetry-collector`, vs. forcing `cuenv` and future clients to carry custom JSON exporters. |
| 5. External OIDC services (errors & logs) | Accept Sentry error envelopes on `POST /api/1/envelope/` using existing `OTLP_ISSUERS` OIDC JWTs (gated by explicit per-issuer `signals` containing `"errors"`). Add `span_id` and `service` columns to `telemetry.errors`, allowlist `platform`, and accept validated custom `fingerprint` arrays from authenticated senders. Keep `/v1/logs` returning `404` and drop HTTP Sentry `log` items. | Directly satisfies `tartan/monorepo` PR `#118` using existing workload identity (no shared secrets), correlates service errors with `(trace_id, span_id)` in `telemetry.spans`, and avoids unbounded log storage cost. | Services wanting 7-day Basin logs later need a separate opt-in change with volume caps and PII review. |
| 6. Collector self-observability | Three independent layers with zero self-dependency: (1) Cloudflare Workers Logs + Traces (`persist: true`, `destinations: []`) + structured PII-free JSON diagnostics + Workers Issues/Log alerts; (2) minimal `GET /status` readiness endpoint monitored by Tartan (`scheduleIssues: true`); (3) existing Tartan `scheduleIssues: true` on `summaries` and `retention`. Collector never binds `TELEMETRY`, wraps with `withTelemetry`, or targets `telemetry.rawkode.tools`. | Zero recursion risk, zero extra Workers or external SaaS accounts, and alerts fire even when Basin pipelines or catalog tokens are down. | Alternative: a separate Tail Worker forwarding to a webhook or third-party Sentry SaaS (adds another Worker and external dependency). |
| 7. Source maps & debug symbols | Read-time symbolication CLI (`tools/symbolicate`) backed by a dedicated private R2 bucket (`rawkode-telemetry-symbols`, 180-day object lifecycle matching `telemetry.errors`, completely separate from `rawkode-analytics`). CI strips `sourcesContent` from JS/TS source maps and uploads split native symbol tables (Breakpad `.sym` / stripped debug tables with `--remap-path-prefix`), keyed by `debug_id`. Collector preserves bounded `debug_id` and `instruction_addr` inside existing `frames` JSON. Workers also enable `upload_source_maps: true` for Cloudflare native logs. | Keeps the edge ingest Worker tiny and fast, eliminates source-code leakage into R2, handles both JS/TS and stripped Rust/native builds, and respects the rule never to put an R2 lifecycle rule on `rawkode-analytics`. | Frames remain raw in Iceberg until viewed through `tools/symbolicate`; un-fingerprinted errors group by type and masked message rather than symbolicated names. Async batch enrichment can layer onto the same R2 layout later without changing ingest. |

## Detailed Design (D1-D7)

### Four Non-Overlapping Auth Modes (Strict Non-Fallback Precedence)

Every request enters exactly one auth mode determined strictly by entrypoint, path, and credential header. A failed credential in one mode MUST NOT fall back to another mode. Auth, signal authorization, `Origin`/CORS verification, and rate-limit checks ALL execute **before** reading or decompressing the request body.

| Surface / Path | Auth Mode | Credential | Project Attribution | Permitted Signals |
| --- | --- | --- | --- | --- |
| Private `Ingest` binding `/api/1/envelope/` | Service binding | `ctx.props.project` | `props.project` (regex `^[a-z0-9][a-z0-9-]{1,62}$`) | Errors + Logs |
| Public `POST /api/1/envelope/` | OIDC JWT | `Authorization: Bearer <jwt>` | `OTLP_ISSUERS[].project` (requires `"errors"` in `signals`) | Errors only (`log` items dropped) |
| Public `POST /api/:id/envelope/` | Public key | `X-Sentry-Auth` (`sentry_key=...`) or `?sentry_key=...` | `PUBLIC_PROJECTS[].project` (numeric `:id` must match `sentry_project_id`, requires `"errors"` in `signals`) | Errors only (`log` items dropped) |
| Public `POST /v1/traces` | OIDC JWT | `Authorization: Bearer <jwt>` | `OTLP_ISSUERS[].project` (requires `"traces"` in `signals`, default on existing entries) | Traces (JSON & protobuf) |
| Public `POST /v1/traces` | Cloudflare native | `X-CF-Telemetry-Token: <secret>` | `CF_WORKER_PROJECTS[resource["service.name"]]` | Traces (JSON only) |
| Public `POST /v1/traces` | Public key | `X-Telemetry-Key: <key>` | `PUBLIC_PROJECTS[].project` (requires `"traces"` in `signals`) | Traces (JSON & protobuf) |
| Public `POST /v1/metrics` | OIDC JWT | `Authorization: Bearer <jwt>` | `OTLP_ISSUERS[].project` (requires `"metrics"` in `signals`, default on existing entries) | Metrics (JSON & protobuf) |
| Public `POST /v1/logs` | None | Refused | — | None (`404`) |
| Public `GET /status` | None | Unauthenticated minimal probe | — | Readiness JSON only |

On `POST /v1/traces`, auth header selection is mutually exclusive: if more than one of `Authorization`, `X-CF-Telemetry-Token`, and `X-Telemetry-Key` is present, return `401` rather than guessing precedence. On `POST /api/1/envelope/`, reject non-`1` project IDs unless authenticated by a matching `PUBLIC_PROJECTS` key; on `POST /api/:id/envelope/`, if `Authorization: Bearer` is present alongside `:id !== "1"`, return `401` (do not fall back to public key auth).

### Configuration Shapes (`wrangler.jsonc` and Secrets)

- **`OTLP_ISSUERS` (extended):** Add optional `signals?: Array<"metrics" | "traces" | "errors">`. Existing entries without `signals` default to `["metrics", "traces"]` so OIDC error intake is strictly opt-in per issuer.
- **`CF_OTLP_TOKENS` (Worker secret, NOT in `wrangler.jsonc`):** JSON array of 1-2 active high-entropy secrets (supporting zero-downtime dual-secret rotation via Infisical), compared with constant-time `crypto.subtle.timingSafeEqual` (over fixed-length SHA-256 digests so lengths never leak).
- **`CF_WORKER_PROJECTS` (`wrangler.jsonc` var):** Explicit map from Cloudflare Worker `service.name` to Basin `project` label (e.g., `{ "star-catcher": "star-catcher" }`). Unlisted Worker names return `403`.
- **`PUBLIC_PROJECTS` (`wrangler.jsonc` var):** Explicit list of revocable, non-secret client configurations:
  ```jsonc
  {
    "project": "cuenv",
    "sentry_project_id": "2",
    "keys": [{ "id": "cuenv-2027-01", "value": "pk_cuenv_...", "active": true }],
    "signals": ["traces"],
    "allow_browser": false,
    "origins": []
  }
  ```
  Setting `active: false` or removing a key revokes it on deploy without changing client code for other keys. Supporting multiple active keys enables seamless rotation. If `allow_browser: true`, `origins` MUST be a non-empty list of exact `https://` origins (never `*`). If `allow_browser: false`, any request carrying an `Origin` header is rejected with `403`.
- **`IP_HASH_SALT` (Worker secret):** Rotatable salt used exclusively to compute `sha256(salt + ":" + cf-connecting-ip)` prefix keys for `PUBLIC_IP_QUOTA`. Raw client IPs are never stored or logged.

### External OIDC Error Contract (`tartan#118` Alignment)

| Contract Field | Specification |
| --- | --- |
| Endpoint | `POST https://telemetry.rawkode.tools/api/1/envelope/` (no `3xx` redirects; trailing slash optional) |
| Authentication | `Authorization: Bearer <oidc-jwt>`, `aud: "https://telemetry.rawkode.tools"`, `ES256`/`RS256`, `maxTokenAge: 24h`, `clockTolerance: 30s`, exact `sub`, `"errors"` in issuer `signals` |
| Encoding & Limits | `content-encoding`: `identity` or `gzip`; max 256 KiB compressed, max 256 KiB unpacked; max 1 `event` item, max 50 frames, max 15 dropped items |
| Project & Environment | `project` strictly from `OTLP_ISSUERS[].project`; `environment` allowlisted `^[a-z0-9][a-z0-9-]{0,31}$` (supports `production`, `staging`, `rehearsal`); invalid values fall back to `"unknown"` |
| Service & Platform | `service` from validated `contexts.service.name` (regex `^[a-z0-9][a-z0-9._-]{0,63}$`, fallback `""`); `platform` allowlisted (`javascript`, `rust`, `native`, `node`, `python`, `go`, `other`, fallback `"other"`) |
| Trace Correlation | `trace_id` from `contexts.trace.trace_id` (32 lowercase hex, all-zero rejected → `""`); `span_id` from `contexts.trace.span_id` (16 lowercase hex, all-zero rejected → `""`) |
| Deduplication | `event_id` normalized to 32 lowercase hex (all-zero rejected → row dropped); at-least-once delivery deduplicated on `event_id` |
| Grouping | Authenticated callers (OIDC and service binding) may supply `fingerprint: string[]` (up to 8 entries, each `^[A-Za-z0-9_.:/-]{1,64}$`, excluding `"{{ default }}"` mixing); collector hashes `${project}|custom|${tokens.join("|")}`. Absent/invalid custom fingerprint falls back to existing type + number-masked value + top 3 in-app function names. |
| Frames | Up to 50 frames, `file` passed through `templatePath`, `fn` validated (`^[A-Za-z0-9_$.:<>/-]{1,128}$`), integer `line`/`col`, boolean `in_app`, optional `debug_id` and `instruction_addr` (validated regex). Source context (`pre_context`, `context_line`, `post_context`) and `vars` stripped. |
| `log` Items | Counted and dropped on HTTP envelopes (never written to `telemetry.logs`); envelope with only dropped items returns `422` |
| Acknowledgement & Retries | `202` with `{"id":"<event_id>"}` (matching Sentry ingest response) on accepted write; `429` / `503` include `Retry-After: 60` (retryable, sender keeps same `event_id`); `400`, `401`, `403`, `404`, `405`, `413`, `415`, `422` are permanent (sender must not retry) |

### OTLP Protobuf Decoder Design (`src/otlp-proto.ts`)

- Implements only the wire messages needed for `ExportTraceServiceRequest` and `ExportMetricsServiceRequest` (`ResourceSpans`/`ResourceMetrics`, `ScopeSpans`/`ScopeMetrics`, `Span`, `Metric`, `Sum`, `Gauge`, `Histogram`, `KeyValue`, `AnyValue`, `InstrumentationScope`, `Resource`, `Status`, `Event`).
- Pure TypeScript, zero runtime code generation (`eval` / `new Function` forbidden), zero heavy `@opentelemetry/*` SDK imports, keeping the Worker bundle small.
- Strict parser invariants:
  - Accepts only wire types `0` (varint), `1` (64-bit), `2` (length-delimited), and `5` (32-bit); immediately rejects deprecated groups (`3`, `4`) and invalid wire types (`6`, `7`) with `400`.
  - Every length-delimited field checks `length >= 0 && offset + length <= end` before slicing.
  - Varints reject sequences exceeding 10 bytes (64-bit overflow) with `400`.
  - Nesting depth counter caps recursive `AnyValue` / `ArrayValue` / `KeyValueList` / submessage parsing at `16`.
  - `fixed64` timestamps (`time_unix_nano`, `start_time_unix_nano`, `end_time_unix_nano`) decode via `DataView.getBigUint64(offset, true)` to preserve precision without IEEE-754 rounding errors before range-checking against `[received - 24h, received + 5m]`.
  - `bytes` IDs (`trace_id` 16 bytes, `span_id` 8 bytes, `parent_span_id` 8 bytes) convert to lowercase hex strings; all-zero `trace_id` or `span_id` are dropped.
  - Unknown fields are boundedly skipped (respecting wire type and remaining buffer) for forward compatibility with newer OTel SDK versions.
  - Per-request item limits abort parsing with `413` before exhausting CPU or memory.
- On `200`, protobuf requests receive `Content-Type: application/x-protobuf` with an empty `Uint8Array(0)` body (valid serialized `ExportTraceServiceResponse` / `ExportMetricsServiceResponse`); JSON requests continue receiving `Content-Type: application/json` with `{}`.

### Cloudflare Workers Native OTLP Trace Scrubbing

Cloudflare's automatic Workers spans include attributes that may carry raw URLs, queries, or peer IP addresses. When `authMode === "cf-otlp"`, the collector MUST apply strict attribute rules in addition to `safeAttributes()`:
- Unconditionally drop `url.full`, `http.url`, `url.query`, `http.target`, `client.address`, `network.peer.address`, `net.peer.ip`, `http.client_ip`, `cloudflare.connecting_ip`.
- Pass `url.path` and `http.route` through `templatePath()` before storage (keeping `url.path` scrubbed of IDs, queries, and emails).
- Retain `service.name`, `faas.version` (mapped to `release` when `service.version` is absent), `http.request.method`, `http.response.status_code`, `cloud.provider`, `cloud.platform`, and `cloudflare.ray_id` (capped/validated as opaque hex/alphanumeric, not PII).
- Note on `tartan#118`: Tartan's gateway already removes `user_agent.original` and raw `url.path` before export; on public-key intake, the collector additionally drops `user_agent.original` and `service.instance.id` unconditionally.

### HTTP Status Code Contract

| Status | Meaning | `Retry-After` | Retryable? |
| --- | --- | --- | --- |
| `200` | OTLP batch accepted (`{}` for JSON, empty bytes for protobuf) | — | — |
| `202` | Sentry envelope accepted (`{"id":"<event_id>"}` on HTTP; empty body kept on binding) | — | — |
| `204` | Valid browser CORS `OPTIONS` preflight for an exact allowed origin | — | — |
| `400` | Malformed envelope, JSON, protobuf, gzip stream, or unsupported wire type / depth > 16 | — | No |
| `401` | Missing, invalid, expired, wrong-audience, revoked, or conflicting credentials | — | No |
| `403` | Valid credential lacking requested signal, mismatched `:id`, unlisted Worker, or disallowed `Origin` | — | No |
| `404` | Unknown path (including `/v1/logs` on public host) | — | No |
| `405` | Non-`POST` method on ingest routes (except `OPTIONS` CORS preflight); non-`GET` on `/status` | — | No |
| `413` | Compressed body, unpacked body, frame/item/span/attribute/event/dropped count over limit | — | No |
| `415` | Unsupported `content-type` or `content-encoding` | — | No |
| `422` | Validly framed envelope with zero storable rows (e.g., only dropped items) | — | No |
| `429` | Per-IP or per-project rate limit exceeded | `60` | Yes |
| `503` | Missing pipeline/quota binding or downstream send failure (also `/status` degraded) | `60` | Yes |

### Source Maps & Native Debug Symbols (`rawkode-telemetry-symbols`)

- Dedicated private R2 bucket `rawkode-telemetry-symbols` declared in `projects/rawkode.tools/observability-collector/infrastructure.cue`:
  - No custom domain, no public access, R2 lifecycle rule expiring objects after 180 days (aligned with `telemetry.errors`).
  - Completely separate from `rawkode-analytics`, which MUST NEVER receive an R2 lifecycle rule.
  - Write-scoped CI token stored in Infisical under a dedicated folder; read-only token for operators running `tools/symbolicate`.
- Object key layout:
  - JS/TS source maps: `js/<project>/<release>/<debug_id>.map.gz` (`sourcesContent` MUST be stripped prior to upload; only VLQ mappings, repo-relative `sources`, `names`, and `debugId` remain).
  - Native/Rust symbol tables: `native/<project>/<release>/<debug_id>.sym.gz` (compact Breakpad `.sym` or split debug line tables compiled with `--remap-path-prefix` so local build directories never leak).
- At ingest, `errorRow()` resolves `debug_id` from matching `debug_meta.images` (by image addr or explicit frame `debug_id`) and keeps:
  - `debug_id`: validated UUID or 16-64 lowercase hex build-id (`^[0-9a-f-]{16,64}$`).
  - `instruction_addr`: validated `^0x[0-9a-f]{1,16}$`.
  - Existing `file` (templated), `fn`, `line`, `col`, `in_app`.
- At read time, `tools/symbolicate` reads rows from `telemetry.errors` (or JSON stdin), fetches matching artifacts from `rawkode-telemetry-symbols` with an in-memory LRU cache, resolves original file/line/col/function names, and marks missing artifacts as `unresolved` without failing.
- Workers also set `upload_source_maps: true` in `wrangler.jsonc` so Cloudflare Workers Logs displays remapped stack traces independently.

## Threat & Abuse Model

| Threat | Attack Vector | Mitigation | Verification |
| --- | --- | --- | --- |
| Public key extraction / replay | Key embedded in desktop/CLI/browser bundle is copied and flooded | Explicitly non-secret; restricted to `errors`/`traces` only (no `metrics`/`logs`), per-IP + per-project rate limits, tight body/item caps, instant deploy-time revocation, WAF rule | Unit + workerd refusal tests |
| Gzip decompression bomb | Small gzip body expands to tens of MiB to OOM Worker | Streaming compressed-byte cap before `DecompressionStream`, unpacked-byte cap after `DecompressionStream`, incremental chunk accumulation (no eager 4 MiB allocation), cancel reader immediately on overflow → `413` | Unit + fuzz + workerd tests |
| Protobuf parser DoS | Deeply nested `AnyValue`, huge length prefixes, 11-byte varints, deprecated groups, `eval` codegen | Static zero-`eval` decoder, max depth 16, strict slice bounds checks, reject wire types 3/4/6/7, cap spans/points/attrs/events per request → `400`/`413` | Unit + binary fuzz tests |
| Project spoofing / cross-tenant poisoning | Caller sets `project`, `service.name`, or `:id` to another project | `project` derived strictly from binding props, OIDC issuer entry, `PUBLIC_PROJECTS` key lookup (verified against `:id`), or `CF_WORKER_PROJECTS` allowlist | Unit + property + workerd tests |
| Grouping / cardinality poisoning | Public caller sends random `fingerprint`, unbounded attributes, or unique `service.instance.id` | Ignore caller `fingerprint` on public intake; validate bounded tokens on authenticated intake; drop `service.instance.id` and `user_agent.original` on public intake; cap attributes/events/frames | Unit + property tests |
| PII & credential exfiltration | Emails, IPv4/IPv6, JWTs, API/GitHub/Stripe/AWS tokens, cookies, queries, frame locals, CF raw URLs/IPs | Field-by-field allowlist row builders, double scrubbing (`scrubText`, `templatePath`, `safeAttributes`), drop CF raw URL/IP span attrs, hash IPs with salt for rate limits, never log bodies/headers/tokens/IPs | Property-based zero-PII + workerd tests |
| Cross-site browser abuse | Malicious website posts forged browser events using a copied key | Strict exact-match `Origin` allowlist when `allow_browser: true` (never `*`), `403` when `Origin` accompanies a non-browser key | Unit + workerd CORS tests |
| OIDC JWKS outage / SSRF | Attacker crafts `iss`/`jku` URL or remote JWKS stalls | Only static `wrangler.jsonc`-configured `jwks_uri` endpoints (never read from JWT), 5s timeout, fail closed (`401`), alert via structured logs | Unit tests |
| Self-observability recursion | Collector failure triggers error send back to collector | Ban `TELEMETRY` binding, `withTelemetry`, and `basin-traces` destination on collector; alert via Cloudflare native + Tartan `/status` probe | Config assertion in `test/e2e.mjs` |
| Source code leakage in symbols | Uploaded `.map` contains `sourcesContent` or Rust binary embeds `$HOME` paths | Strip `sourcesContent` before upload, require `--remap-path-prefix`, private R2 bucket with 180d lifecycle, no public bucket URL | Unit test on uploader + bucket config review |

## Rate Limits, Payload Caps, and Quotas

### Payload & Item Caps

| Limit | Worker Binding | OIDC Error Intake | Public Key Error Intake | OIDC OTLP (JSON/Proto) | CF Native OTLP (JSON) | Public Key OTLP Traces |
| --- | --- | --- | --- | --- | --- | --- |
| Compressed bytes | identity only (`415`) | 256 KiB | 64 KiB | 4 MiB | 4 MiB | 128 KiB |
| Unpacked bytes | 256 KiB | 256 KiB | 64 KiB | 4 MiB | 4 MiB | 256 KiB |
| Events / Spans / Metrics | 1 event, 200 logs | 1 event, 0 logs | 1 event, 0 logs | bounded per batch | bounded per batch | max 64 spans |
| Frames / Attributes / Events | 50 frames | 50 frames | 30 frames | 32 attrs, 8 events/span | 32 attrs, 8 events/span | 16 attrs, 4 events/span |
| Dropped envelope items | 15 | 15 | 5 | — | — | — |
| Protobuf nesting depth | — | — | — | 16 | — | 16 |

### Rate-Limit Bindings (`wrangler.jsonc`)

| Binding | `namespace_id` | Default Limit | Key Format | Applies To |
| --- | --- | --- | --- | --- |
| `QUOTA` (existing) | `"20260101"` | 300 / 60s per colo | `<project>`, `otlp:<project>`, `oidc-errors:<project>`, `cf-otlp:<project>` | Worker binding, OIDC, CF native |
| `PUBLIC_IP_QUOTA` (new) | `"20260102"` | 10 / 60s per colo | `ip:<sha256_prefix(IP_HASH_SALT, ip)>:<project>:<signal>` | Public-key errors & traces |
| `PUBLIC_PROJECT_QUOTA` (new) | `"20260103"` | 60 / 60s per colo | `pub:<project>:<signal>` | Public-key errors & traces |

Workers `ratelimits` bindings count independently per Cloudflare colocation and sync eventually in the background; `namespace_id` values MUST be unique across all three bindings so counters do not collide. Pair these with a Cloudflare WAF rate-limiting rule on `telemetry.rawkode.tools` as global defense-in-depth against distributed floods.

## Basin Schema & Pipeline Implications

- **`telemetry.spans`, `telemetry.metrics`, `telemetry.logs`:** Zero schema changes required. Existing columns cover Workers, installed apps, browsers, `cuenv`, and Tartan.
- **`telemetry.errors`:** Add 2 optional string columns (`span_id`, `service`) to `basin/telemetry_errors.sql` and `ErrorRow` (16 → 18 columns), and allowlist `platform` instead of hardcoding `"javascript"`. Keep `debug_id` and `instruction_addr` inside the existing `frames` JSON string column.
- **Basin Pipelines sink immutability:** Per `projects/rawkode.tools/observability-collector/basin/README.md` and `infrastructure.cue`:
  - `telemetry_errors_stream` has a single `value` JSON column, so its stream ID in `wrangler.jsonc` never changes.
  - Sinks and pipeline SQL cannot be updated in place, and a Basin Catalog sink cannot attach to an incompatible existing table.
  - **Migration path:** (1) Run Star Catcher's staging proof first on the existing 16-column pipeline. (2) Before connecting production error senders (starting with Tartan), test adding `span_id` and `service` via PyIceberg `update_schema().add_column(...)` and replacing only `telemetry_errors_pipeline`. (3) If Cloudflare Pipelines rejects schema evolution on an existing sink table, drop the staging-only `telemetry.errors` table (containing zero production rows) and recreate `telemetry_errors_sink` + `telemetry_errors_pipeline` with the 18-column schema; if production rows already exist by Gate 2, create `telemetry.errors_v2` (following the `short_link_redirects` precedent).
- **Retention & R2 separation:** `telemetry.*` retention is unchanged (errors 180d, logs 7d, metrics 90d, spans 14d, daily summaries 5y). `rawkode-analytics` MUST NEVER have an R2 lifecycle rule. Symbol artifacts live exclusively in `rawkode-telemetry-symbols` (180-day lifecycle).
- **Deduplication:** Preserve at-least-once semantics on `event_id`, `log_id`, `point_id`, and `(trace_id, span_id)`. Reject all-zero `event_id`, `trace_id`, and `span_id`.

## Verification Strategy

All CI verification runs locally without production credentials:

1. **Unit tests (`bun test`):**
   - All 4 auth modes, mutually exclusive header check, strict non-fallback, key rotation/revocation, `signals` gating, exact-origin CORS and non-browser `Origin` rejection.
   - Sentry envelope parser (binding, OIDC gzip, public tight caps, `log` item dropping).
   - OTLP JSON & protobuf decoders (`spanRows`, `metricRows`, `BigInt` nanosecond precision, lowercase hex IDs, all-zero ID rejection, unknown-field skipping).
   - Streaming compressed + unpacked byte caps, dual rate-limit enforcement, row allowlist builders, custom vs. derived fingerprinting, Cloudflare raw URL/IP attribute stripping, `/status` readiness, and `tools/symbolicate` (JS/TS, native, missing artifact fallback, `sourcesContent` stripping check).
2. **Fuzz tests (deterministic CI corpus + randomized mutator harness):**
   - Sentry envelope framing parser, OTLP JSON decoder, OTLP protobuf binary decoder (truncated buffers, invalid/deprecated wire types, 11-byte varints, depth > 16, huge length claims, invalid UTF-8, zero IDs).
   - Gzip streaming decompression and bomb guard.
   - `scrubText`, `templatePath`, and `safeAttributes` on malformed/adversarial inputs including a ReDoS latency ceiling.
3. **Property-based tests (seeded deterministic generator, e.g. `fast-check`):**
   - **Allowlist invariant:** Across arbitrary extra keys and nested payloads, zero unlisted keys survive in any of the 4 row builders.
   - **Deduplication idempotency:** `event_id` preserved; `log_id` and `point_id` identical across redeliveries; points differing only in dropped attributes retain distinct `point_id`; `(trace_id, span_id)` deterministic.
   - **URL path templating invariant:** No scheme, host, query, fragment, email, numeric ID, UUID, hex ID, or long opaque token survives `templatePath`; static segments and `{param}` templates remain intact.
   - **Zero-PII invariant:** Seeded emails, IPv4, IPv6, JWTs, bearer/GitHub/Stripe/AWS tokens, cookies, API keys, and passwords injected into every surface, header, path, frame, message, attribute, event, and diagnostic log never appear in output rows or collector logs.
4. **Executable acceptance & integration tests (`workerd` + disposable SQLite PyIceberg catalog):**
   - Real `@rawkodeacademy/worker-telemetry` + real `star-catcher` (including thrown exception) + real `telemetry-collector` → `telemetry.errors` and `telemetry.logs`.
   - Cloudflare native OTLP/JSON trace fixture → `telemetry.spans` (matching `trace_id`, stripped raw URL/IP attributes).
   - Installed app / `cuenv`-shaped OTLP `application/x-protobuf` (identity & gzip) + public key → `telemetry.spans`, plus desktop/browser Sentry envelope + public key + CORS → `telemetry.errors`.
   - External OIDC service (`tartan`-shaped ES256/RS256 JWT) sending Sentry envelope → `telemetry.errors` (`span_id`, `service`, custom `fingerprint`) + correlated OTLP trace → `telemetry.spans` joined on `(trace_id, span_id)`.
   - Refusal proofs: forged envelope, revoked/unknown key, public key hitting `/v1/metrics` or sending `log` items, `/v1/logs` returning `404`, disallowed `Origin`, compressed and unpacked gzip bombs (`413`), rate-limited IP and project (`429` + `Retry-After: 60`), missing pipeline binding (`503` + `/status` returning `503`), and anti-recursion config check.
   - Disposable SQLite PyIceberg catalog tests verifying the 18-column `telemetry.errors` schema stays compatible with `basin/retention.py`, `basin/summarise.py`, and `basin/queries.sql`.

## Rollout and Rollback

1. **Phase 1 — Worker error proof:** Extend `test/e2e.mjs` for thrown `star-catcher` errors; deploy ephemeral `staging` probe, confirm row and zero PII in `telemetry.errors` after sink roll (up to 5 min), confirm stream HTTP endpoints disabled, remove probe, record sanitized evidence in issue `#1`.
2. **Phase 2 — Self-observability & schema:** Ship `GET /status`, structured PII-free diagnostics, Cloudflare Workers Issues/Log alerts, Tartan `/status` monitor, and evolve `telemetry.errors` (18 columns: add `span_id`, `service`, allowlist `platform`) before any production error sender connects.
3. **Phase 3 — External OIDC error intake:** Enable per-issuer `signals: ["errors"]` for Tartan staging and complete `tartan#118` staging verification (`event_id`, `(trace_id, span_id)` join, zero PII, trigger removal).
4. **Phase 4 — OTLP protobuf & public-key intake:** Deploy hardened `read()`, `src/otlp-proto.ts`, `PUBLIC_PROJECTS`, `PUBLIC_IP_QUOTA`, `PUBLIC_PROJECT_QUOTA`, CORS, and Cloudflare WAF rate-limit rule. Verify `cuenv` (`http/protobuf`) and browser/app staging reports.
5. **Phase 5 — Cloudflare Workers native traces:** Deploy `X-CF-Telemetry-Token` + `CF_WORKER_PROJECTS` + Cloudflare span attribute scrubbing, update `packages/worker-telemetry` to omit `tracesSampleRate`, provision `basin-traces` destination, confirm handshake, and enable on `star-catcher` first (`head_sampling_rate: 1.0`, `persist: false`).
6. **Phase 6 — Symbols & docs:** Provision `rawkode-telemetry-symbols` (180d lifecycle), ship CI uploader (`sourcesContent`-stripped) and `tools/symbolicate`, enable `upload_source_maps: true` on Workers, and update `README.md`.

**Rollback:** Revert/disable public keys (`active: false`) or remove `"errors"` from an OIDC issuer to cut off callers immediately; detach `destinations: ["basin-traces"]` per Worker to halt trace export; revert collector deploy safely without modifying Basin streams or historical Iceberg snapshots. If Cloudflare blocks same-account Worker custom-domain OTLP export during Phase 5 handshake, fall back to Sentry SDK `transaction` items over `TELEMETRY` (`tracesSampleRate: 0.1`).

## Alternatives Considered

- **Sentry SDK transactions over `TELEMETRY` binding (primary):** Rejected as default because it incurs Worker CPU/serialization cost and misses Cloudflare platform-internal spans. Retained as the documented fallback if Cloudflare blocks same-account Worker OTLP destinations.
- **JSON-only OTLP (refuse protobuf):** Rejected because `cuenv` (`crates/cuenv/src/otel.rs`) supports `http/protobuf` only and refuses other protocols, and standard Rust/Go/mobile SDKs default to protobuf.
- **Durable Object global rate limiter:** Rejected for Gate 2 because per-colo Worker `ratelimits` plus Cloudflare WAF rate limiting bound abuse without adding DO cost, latency, or a stateful failure mode.
- **Inline synchronous Worker symbolication:** Rejected because parsing multi-megabyte source maps or native symbol tables inside the edge ingest Worker risks CPU/memory exhaustion and couples ingest reliability to symbol availability.
- **External Tail Worker / third-party Sentry SaaS for collector self-observability:** Rejected because Cloudflare native Workers Logs/Traces/Issues plus a Tartan-monitored `/status` probe require zero extra Workers or third-party dependencies.
- **Accepting OTLP `/v1/logs` or HTTP Sentry `log` items:** Rejected to bound storage cost and PII exposure; Workers already ship logs privately over `TELEMETRY` with a 7-day cutoff.
