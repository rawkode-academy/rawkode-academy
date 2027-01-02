## Context

On `main` (`edd17489139914f234c1d81364373524cc1f58e7`), `rawkode-tools-telemetry-collector` exposes two entrypoints (`src/index.ts`):

1. Named service binding `Ingest` (private, `props: { project }`) calling `ingest()` (`src/collector.ts`) for uncompressed `POST /api/1/envelope/` Sentry envelopes up to 256 KiB containing at most 1 error event and 200 log items. Rows are rebuilt field by field (`src/rows.ts`), double-scrubbed with `packages/worker-telemetry/src/scrub.ts`, and written to `ERRORS` and `LOGS` pipeline bindings.
2. Public default handler on `telemetry.rawkode.tools` (`workers_dev: false`, `preview_urls: false`) calling `ingestOtlp()` (`src/collector.ts`) for `POST /v1/metrics` and `POST /v1/traces` with `application/json` (identity or gzip, up to 4 MiB unpacked), authenticated exclusively via `OTLP_ISSUERS` OIDC JWTs (`src/auth.ts`, `aud: "https://telemetry.rawkode.tools"`, `ES256`/`RS256`, `maxTokenAge: 24h`, `clockTolerance: 30s`). `/v1/logs` returns `404`. `wrangler.jsonc` currently sets `"observability": { "enabled": true, "logs": { "enabled": true, "invocation_logs": false }, "traces": { "enabled": false } }`.

Basin streams, Iceberg sinks, pipelines, and catalog tokens live in `projects/rawkode.tools/observability-collector/infrastructure.cue` and `basin/telemetry_*.sql`. `telemetry.errors` is currently empty/uncreated (Basin sinks create their Iceberg table on first write); its SQL defines 16 columns (missing `span_id`, `service`, and nullable `http_status`, and `src/rows.ts` hardcodes `platform: "javascript"`). `projects/rawkode.tools/star-catcher/src/index.ts` catches non-2xx GitHub responses and logs `console.error`, but throws uncaught on invalid JSON (`response.json()`) or fetch network failure; its `wrangler.jsonc` currently exports to `grafana-traces` and `grafana-logs`.

```text
  Cloudflare Worker (withTelemetry: omit tracesSampleRate/tracesSampler)
     ├── TELEMETRY service binding (props.project) ──► Ingest (private)
     └── CF Workers Observability OTLP/JSON ─────────► telemetry.rawkode.tools/v1/traces
         (2-phase: pre-body X-CF-Telemetry-Token + cf-otlp:ingest;
          post-parse empty handshake + per-resourceSpans CF_WORKER_PROJECTS)

  External OIDC Service (Tartan, rawkode.cloud)
     ├── Bearer OIDC JWT (dedicated sub, "errors") ──► telemetry.rawkode.tools/api/1/envelope/
     └── Bearer OIDC JWT (JSON or proto, gzip/id) ───► telemetry.rawkode.tools/v1/{metrics,traces}

  Installed App / CLI (cuenv, desktop, mobile) & Browser
     ├── OPTIONS (unauth, exact Origin CORS) ────────► /api/:id/envelope/ & /v1/traces (204)
     ├── X-Sentry-Auth / ?sentry_key= (:id >= 2) ────► telemetry.rawkode.tools/api/:id/envelope/ (errors only)
     └── X-Telemetry-Key (JSON/proto, gzip/id) ──────► telemetry.rawkode.tools/v1/traces (spans only)

                                    │
    Pre-body Auth/Origin/CORS ─► Rate Limits (QUOTA | PUBLIC_IP / GLOBAL / PROJECT) ─► Streaming Cap
                                    │
        Decode (JSON / Proto3 / Envelope) ─► Post-parse cf-otlp attr allowlist ─► Double Scrub
                                    │
            ERRORS (19 cols) / LOGS / METRICS / SPANS ─► Basin Iceberg (telemetry.*)

  CI Uploads (sourcesContent stripped) ──► private R2: rawkode-telemetry-symbols (180d lifecycle)
  Operators (read-time Bun/TS CLI)    ──► tools/symbolicate (re-validates R2 key segments)

  Self-Observability (NO self-binding, NO TELEMETRY, NO basin-traces):
     telemetry-collector ──► CF Logs + Traces (0.05) + Issues (persist: true, destinations: [])
     tools/telemetry-collector-monitor (no flake.nix) ──► GET telemetry.rawkode.tools/status
     Tartan scheduleIssues ──► monitor, summaries (02:23 UTC), retention (03:23 UTC)
```

## Open Decisions (Recommended Defaults & Owner Trade-Offs)

| Choice | Recommended Default | Why | Remaining Trade-Off / Alternative |
| --- | --- | --- | --- |
| 1. Schema-first + Worker error proof | Evolve `basin/telemetry_errors.sql` and `src/rows.ts` to the final **19 columns** (`span_id`, `service`, nullable `http_status`) **before** running the live `star-catcher` staging error probe while `telemetry.errors` is empty/uncreated. Prove `star-catcher` throwing in `workerd` (stubbed invalid JSON / network failure) and live staging, verify zero PII, remove probe, and record evidence in issue `#1`. | Basin sinks cannot alter existing table columns or attach to incompatible tables; deploying the 19-column schema first means the first write creates `telemetry.errors` cleanly with zero sink replacement or `errors_v2` risk. | None (Round 1 resolved `M1`/`Q1`). |
| 2. Worker traces & sampling | Two-phase Cloudflare native Workers Observability OTLP/JSON export (`basin-traces`, `persist: false`, dual-secret `X-CF-Telemetry-Token`, per-`resourceSpans` `CF_WORKER_PROJECTS`, explicit span-attribute allowlist). Omit `tracesSampleRate` and `tracesSampler` in `packages/worker-telemetry`. Retire `star-catcher`'s `grafana-traces`/`grafana-logs` after Basin staging proof. Default `head_sampling_rate`: `0.1` HTTP, `1.0` cron/staging, `0.01`-`0.05` edge. | Captures automatic platform spans with native `trace_id` correlation and zero SDK tracing CPU cost; explicit allowlist blocks headers/IPs/D1 SQL/KV/R2 keys. | **Owner trade-off:** Head sampling drops 90%-99% of HTTP Worker error spans; requires Workers Traces billing and one static secret header; same-account handshake must be confirmed. Fallback: Sentry `transaction` items over `TELEMETRY` (`tracesSampleRate: 0.1`). |
| 3. Public intake (apps & browsers) | Revocable non-secret 32-char lowercase alphanumeric keys (`^[a-z0-9]{32}$`), reserving `sentry_project_id: "1"` strictly for OIDC/binding and forbidding shared `project` labels with trusted senders. Unauthenticated exact-origin `OPTIONS` preflights on both `/api/:id/envelope/` and `/v1/traces`, CORS on `204` and `POST`, three rate-limit bindings (`PUBLIC_IP_QUOTA`, `PUBLIC_IP_GLOBAL_QUOTA`, `PUBLIC_PROJECT_QUOTA`), fail-closed `IP_HASH_SALT`/`cf-connecting-ip`, Free/Pro IP-only WAF baseline, double scrubbing. | Assumes shipped keys are public and extractable; prevents cross-project IP multiplication, spoofing of trusted projects, and broken browser preflights. | **Owner trade-off:** Per-colo Workers `ratelimits` + Free/Pro IP-only WAF (30 req/10s/IP) can still absorb multi-colo bursts into Basin (`$0.10/GB`) before key revocation. Alternative: Durable Object global limiter or paid WAF header rules. |
| 4. OTLP wire format | Static, zero-`eval` pure-TS proto3 decoder accepting packed and unpacked `fixed64`/`double`, `sfixed64`, signed `int64` varints (JSON-safe normalized), fatal UTF-8, field `0`/10th-byte/depth-16 checks, `BigInt` span duration across JSON and protobuf, explicit numeric batch caps (10,000 metric points / 2,000 spans per 4 MiB OIDC/CF batch), uncompressed `cuenv` `application/x-protobuf` and gzipped protobuf. | `cuenv` (`opentelemetry-otlp 0.33.1`, `http-proto`, no `gzip-http`) exports uncompressed protobuf only and refuses JSON. | Adds ~350-500 LOC decoder + canonical cross-encoder differential tests + fuzz corpus vs. rewriting client exporters. |
| 5. External OIDC services (`tartan#118`) | Accept errors on `POST /api/1/envelope/` using a **dedicated OIDC `sub`** (`tartan-errors`, separate from `tartan-telemetry` and `tartan-collector`), nullable `http_status` (`100..599`), `event_id` header/payload precedence & 36-char UUID normalization, `Content-Type: application/json` on `202 {"id":"..."}`, reject empty `fingerprint: []`, expanded `frames.fn` (`<= 256` chars, scrubbed). Keep `/v1/logs` `404` and drop HTTP `log` items. | Enforces `tartan#118`'s rule that an existing OTLP audience confers no new permission, maps HTTP `502` cleanly, and preserves real Rust trait/closure/generic stacks. | External 7-day Basin logs remain deferred to a separate opt-in change. |
| 6. Collector self-observability | Set `observability.logs` (`enabled: true`, `persist: true`, `invocation_logs: false`, `destinations: []`), `observability.traces` (`enabled: true`, `persist: true`, `head_sampling_rate: 0.05`, `destinations: []`), `observability.issues` (`enabled: true`). Harden `GET /status` (`Cache-Control: no-store`, always checks the 5 core bindings, conditionally checks public quotas/`IP_HASH_SALT` when `PUBLIC_PROJECTS` is non-empty and `CF_OTLP_TOKENS` when `CF_WORKER_PROJECTS` is non-empty). Standalone `tools/telemetry-collector-monitor/` (no `flake.nix`) + `"telemetry.rawkode.tools"` in `tartan.cue` `environments.monitoring.hosts`. Log `project: "unknown"` on `401`/`403`. | Prevents Workers Traces billing amplification under floods, avoids the `flake.nix` restriction in `monitoring`, avoids false `503` outages during Phases 2-3, and guarantees zero self-recursion or Basin dependency. | Alternative: separate Tail Worker forwarding to a webhook/Sentry SaaS. |
| 7. Source maps & debug symbols | Read-time Bun/TS CLI (`tools/symbolicate`) over dedicated private R2 bucket `rawkode-telemetry-symbols` (`cloudflare_r2_bucket_lifecycle` 180d, Infisical folder in `infrastructure/bootstrap/infrastructure.cue`). Native frames store ASLR-normalized `rel_addr = instruction_addr - image_addr`; JS resolves `debug_id` from `debug_meta.images[].code_file` before `templatePath` (in both `scrubEvent` and `errorRow`). Strict `release` (no `..`) and lowercase `debug_id` validation. Workers set `upload_source_maps: true`. | Fixes PIE/ASLR native offset lookup, prevents R2 key traversal and `scrubEvent` breakage, keeps `rawkode-analytics` free of R2 lifecycle rules, and avoids inline Worker OOM risk. | **Owner trade-off:** Frames remain raw in Iceberg until viewed via `tools/symbolicate`; async batch enrichment can layer onto the same R2 layout later. |

## Detailed Design (D1-D7)

### Four Non-Overlapping Auth Modes & Pre-Body vs. Post-Parse Ordering

Every request enters exactly one auth mode determined strictly by entrypoint, path, and credential header. A failed credential in one mode MUST NOT fall back to another mode.

| Surface / Path | Auth Mode | Pre-Body Checks | Post-Parse Attribution & Behavior | Permitted Signals |
| --- | --- | --- | --- | --- |
| Private `Ingest` binding `/api/1/envelope/` | Service binding | `ctx.props.project` (`^[a-z0-9][a-z0-9-]{1,62}$`), `QUOTA` (`<project>`), `identity` only, 256 KiB cap | `props.project` | Errors + Logs |
| Public `POST /api/1/envelope/` | OIDC JWT | Reject if `X-Sentry-Auth` or `?sentry_key=` present (`401`). Verify `Authorization: Bearer <jwt>`, dedicated `"errors"` `sub` & `signals`, `oidc-errors:<project>` quota, `Content-Type`, `Content-Encoding`, 256 KiB compressed/unpacked cap | `OTLP_ISSUERS[].project`; drop `log` items | Errors only |
| Public `POST /api/:id/envelope/` (`:id >= 2`) | Public key | Reject if `Authorization: Bearer` present (`401`). Parse `X-Sentry-Auth` / `?sentry_key=`, match active key in `PUBLIC_PROJECTS` (`sentry_project_id === :id`), check `"errors"` signal, `Origin`/CORS, `IP_HASH_SALT`/`cf-connecting-ip`, 3 public quotas, `Content-Type`, `Content-Encoding`, 64 KiB cap | `PUBLIC_PROJECTS[].project`; ignore caller `fingerprint`; drop `log` items | Errors only |
| Public `OPTIONS /api/:id/envelope/` (`:id >= 2`) | Unauth CORS preflight | Exact `Origin` match against `PUBLIC_PROJECTS` entry `:id` where `allow_browser: true && signals.includes("errors")` | `204` + full CORS headers; `403` otherwise | Preflight only |
| Public `POST /v1/traces` | OIDC JWT | Mutually exclusive auth headers (`401` if >1 present). Verify JWT, `"traces"` signal, `otlp:<project>` quota, `Content-Type`, `Content-Encoding`, 4 MiB cap | `OTLP_ISSUERS[].project`; max 2,000 spans | Traces (JSON & proto) |
| Public `POST /v1/traces` | Cloudflare native (`cf-otlp`) | Constant-time `X-CF-Telemetry-Token`, token-scoped `cf-otlp:ingest` quota on `QUOTA`, `Content-Type: application/json`, `identity`/`gzip`, 4 MiB cap | Empty `{}` or `{"resourceSpans": []}` → `200 {}` (handshake). Else resolve `project` **per `resourceSpans`** via `CF_WORKER_PROJECTS[resource["service.name"]]`; drop unlisted entries (`unlisted_worker` counter, `project: "unknown"`, zero rows written) and return `200 {}` even when all entries are unlisted (including Cloudflare's create-time preflight test span). Max 2,000 spans. | Traces (JSON only) |
| Public `POST /v1/traces` | Public key | `X-Telemetry-Key`, `"traces"` signal, `Origin`/CORS, `IP_HASH_SALT`/`cf-connecting-ip`, 3 public quotas, `Content-Type`, `Content-Encoding`, 128 KiB compressed / 256 KiB unpacked cap | `PUBLIC_PROJECTS[].project`; drop `service.instance.id` & `user_agent.original`; max 64 spans | Traces (JSON & proto) |
| Public `OPTIONS /v1/traces` | Unauth CORS preflight | Exact `Origin` match against union of `origins` across `PUBLIC_PROJECTS` entries where `allow_browser: true && signals.includes("traces")` | `204` + full CORS headers; `403` otherwise | Preflight only |
| Public `POST /v1/metrics` | OIDC JWT | Verify JWT, `"metrics"` signal, `otlp:<project>` quota, `Content-Type`, `Content-Encoding`, 4 MiB cap (public keys return `403`) | `OTLP_ISSUERS[].project`; max 10,000 data points | Metrics (JSON & proto) |
| Public `POST /v1/logs` | None | Refused | — | None (`404`) |
| Public `GET /status` | None | Unauthenticated minimal probe | Validates bindings + secrets; `Cache-Control: no-store` | Readiness JSON only |

Mutual exclusivity and namespace separation:
- `sentry_project_id: "1"` is reserved exclusively for Worker binding and OIDC `POST /api/1/envelope/`. Public keys MUST use numeric `sentry_project_id` matching `^(?:[2-9]|[1-9]\d+)$` (integer `>= 2`, no leading zeros); non-numeric or leading-zero `:id` paths return `404`. A public key sent to `/api/1/envelope/` returns `401`, and `Authorization: Bearer` sent to `/api/:id/envelope/` (`:id !== "1"`) returns `401`.
- Sending both `Authorization: Bearer` and `X-Sentry-Auth` / `?sentry_key=` on `/api/:id/envelope/`, or more than one of `Authorization`, `X-CF-Telemetry-Token`, and `X-Telemetry-Key` on `/v1/traces`, returns `401`.
- `PUBLIC_PROJECTS[].project` labels MUST NOT overlap with any `project` in `OTLP_ISSUERS`, `CF_WORKER_PROJECTS`, or Worker `TELEMETRY` bindings, preventing untrusted callers from poisoning trusted project telemetry or spoofing `environment: "production"`.

### Browser CORS Preflight & Sentry Envelope Media Contract

- **Unauthenticated `OPTIONS` preflight (`204`):**
  - `Access-Control-Allow-Origin: <exact Origin>` (never `*`)
  - `Vary: Origin`
  - `Access-Control-Allow-Methods: POST, OPTIONS`
  - `Access-Control-Allow-Headers: Content-Type, Content-Encoding, X-Telemetry-Key, X-Sentry-Auth`
  - `Access-Control-Max-Age: 600`
- **Browser `POST` responses (`200`, `202`, `4xx`, `503`):** When `Origin` matches an allowed origin for the endpoint/key, echo `Access-Control-Allow-Origin: <exact Origin>` and `Vary: Origin` so browser error handling can inspect refusals; omit both headers when `Origin` is absent or disallowed.
- **HTTP Sentry envelope media types:** Accept `Content-Type` matching `application/x-sentry-envelope`, `text/plain` (with optional `; charset=...`), or absent/empty `Content-Type`; reject all other media types with `415`. Accept `Content-Encoding` of `identity` (or absent) or `gzip`; reject all others with `415`.
- **Public key & `X-Sentry-Auth` grammar:** Public key values MUST match `^[a-z0-9]{32}$` (no hyphens or underscores, compatible with `@sentry/core`'s `\w+` DSN regex). `X-Sentry-Auth` matches case-insensitive `Sentry ` followed by comma-separated `key=value` pairs containing exactly one `sentry_key=<32-char>`. Duplicate `sentry_key` parameters or conflicting `X-Sentry-Auth` + `?sentry_key=` values return `401`.

### Configuration Shapes (`wrangler.jsonc` and Secrets)

- **`OTLP_ISSUERS` (extended):** Add optional `signals?: Array<"metrics" | "traces" | "errors">`. Existing entries without `signals` default to `["metrics", "traces"]`. To enforce `tartan#118`'s rule that an existing OTLP audience confers no new permission, error intake requires a **separate entry with a dedicated `sub`** (e.g., `subjects: ["tartan-errors"]`, `signals: ["errors"]`), keeping `tartan-telemetry` and `system:serviceaccount:tartan:tartan-collector` scoped strictly to `["metrics", "traces"]`.
- **`CF_OTLP_TOKENS` (Worker secret):** JSON array of 1-2 active high-entropy secrets (zero-downtime dual-secret rotation via Infisical), verified by SHA-256 hashing both sides and calling `crypto.subtle.timingSafeEqual`.
- **`CF_WORKER_PROJECTS` (`wrangler.jsonc` var):** Explicit map from Cloudflare Worker `service.name` to Basin `project` label. Unlisted entries in a batch (including all-unlisted batches and Cloudflare's create-time preflight test span) are dropped with zero rows written, logged as `unlisted_worker` (`project: "unknown"`), and answered with `200 {}`.
- **`PUBLIC_PROJECTS` (`wrangler.jsonc` var):**
  ```jsonc
  {
    "project": "cuenv-cli",
    "sentry_project_id": "2",
    "keys": [{ "id": "cuenv-2027-01", "value": "a1b2c3d4e5f60718293a4b5c6d7e8f90", "active": true }],
    "signals": ["traces"],
    "allow_browser": false,
    "origins": []
  }
  ```
  `allow_browser: true` requires a non-empty list of exact `https://` origins (never `*`). `allow_browser: false` rejects any request carrying `Origin` with `403`. Setting `active: false` revokes a key immediately on deploy.
- **`IP_HASH_SALT` (Worker secret):** Required rotatable salt for `sha256(salt + ":" + cf-connecting-ip)` prefix keys on `PUBLIC_IP_QUOTA` and `PUBLIC_IP_GLOBAL_QUOTA`. If `IP_HASH_SALT` is missing, public-key intake fails closed with `503`. If `cf-connecting-ip` is absent on a public-key request, reject with `403` (never collapse missing IPs onto one shared key or fall back to an untrusted header).

### External OIDC Error Contract (`tartan#118` Alignment)

| Contract Field | Specification |
| --- | --- |
| Endpoint | `POST https://telemetry.rawkode.tools/api/1/envelope/` (no `3xx` redirects; trailing slash optional) |
| Authentication | `Authorization: Bearer <oidc-jwt>`, `aud: "https://telemetry.rawkode.tools"`, `ES256`/`RS256`, `maxTokenAge: 24h`, `clockTolerance: 30s`, dedicated `sub` (e.g., `tartan-errors`), `signals: ["errors"]` |
| Media & Limits | `Content-Type`: `application/x-sentry-envelope`, `text/plain`, or absent; `Content-Encoding`: `identity` or `gzip`; max 256 KiB compressed/unpacked; max 1 `event`, max 50 frames, max 15 dropped items |
| `event_id` Precedence | Applies to `event` items only (private `Ingest` log-only envelopes are unaffected). Parse envelope header `event_id` and event payload `event_id`. Normalize 36-char dashed UUID or 32-char hex to lowercase 32-char hex; reject all-zero. If both are present and differ, or if one is valid while the other is present-but-malformed → `400`; if only one side is present and valid → use it; if neither side is present/valid for an `event` item → `422`. |
| Project & Environment | `project` strictly from `OTLP_ISSUERS[].project`; `environment` allowlisted `^[a-z0-9][a-z0-9-]{0,31}$` (supports `production`, `staging`, `rehearsal`, fallback `"unknown"`) |
| `release` | `^[A-Za-z0-9][A-Za-z0-9._@+-]{0,63}$` explicitly rejecting `..` (permits `cuenv@0.94.0` and `1.2.3+deadbeef`, prevents R2 path traversal; fallback `"unknown"`) |
| `service`, `platform`, `http_status` | `service` from validated `contexts.service.name` (`^[a-z0-9][a-z0-9._-]{0,63}$`, fallback `""`); `platform` allowlisted (`javascript`, `rust`, `native`, `node`, `python`, `go`, `other`, fallback `"other"`); nullable `http_status` from `contexts.response.status_code` (integer `100..599`, serialized as `"502"` or `""` string in `workerd` `rows.errors` before `telemetry_errors.sql` casts it via `CAST(NULLIF(json_get_str(value, 'http_status'), '') AS INT)` to Iceberg `INT` `502` / `NULL`, mapping `tartan#118`'s `502`) |
| Trace Correlation | `trace_id` (32 lowercase hex, all-zero → `""`) and `span_id` (16 lowercase hex, all-zero → `""`) from `contexts.trace` |
| Grouping (`fingerprint`) | Authenticated callers (OIDC and Worker binding) may supply `fingerprint: string[]` with **1 to 8** entries (empty `[]` rejected → fallback to derived grouping), each `^[A-Za-z0-9_.:/-]{1,64}$`, no `"{{ default }}"` mixing. Collector hashes `${project}|custom|${tokens.join("|")}`. |
| Frames | Up to 50 frames (30 public). `file` passed through `templatePath`. `fn` allows printable ASCII up to 256 chars (`^[\x20-\x7e]{1,256}$`, rejecting control chars `[\x00-\x1f\x7f]`) passed through `scrubText(..., 256)` — preserving Rust traits/generics/closures (`<A as B<C>>::call`, `foo::{{closure}}`) and JS names (`async fetch`, `Object.<anonymous>`, `[native code]`). Note: `scrubText()` deterministically rewrites 40+ char snake_case identifiers to `[token]` and hex-only `::` segments to `[ip]`; Gate 2 unit tests assert those exact redacted forms rather than expecting raw survival. Optional `debug_id` and ASLR-relative `rel_addr`. Source context and `vars` stripped. |
| `log` Items & Ack | Drop `log` items on HTTP envelopes (`422` if no event remains). Return `202` with `Content-Type: application/json` and `{"id":"<event_id>"}` (empty body kept on private binding). `429`/`503` include `Retry-After: 60` (retryable with same `event_id`); `4xx` except `429` are permanent. |

### OTLP Protobuf Decoder Design (`src/otlp-proto.ts`)

- Implements only `ExportTraceServiceRequest` and `ExportMetricsServiceRequest` messages in static pure TypeScript (zero `eval` / `new Function`, zero `@opentelemetry/*` SDK imports).
- Required proto3 wire encodings and safety checks:
  - Wire types `0` (varint), `1` (64-bit), `2` (length-delimited), `5` (32-bit) only; reject deprecated groups (`3`, `4`) and invalid wire types (`6`, `7`) with `400`.
  - Reject field number `0` (`tag === 0` or `fieldNumber === 0`), truncated varints at EOF, and 10th-byte varint overflow (`byte > 0x01` for unsigned 64-bit / non-canonical overflow) with `400`.
  - Decode strings with `new TextDecoder("utf-8", { fatal: true })`; invalid UTF-8 returns `400`.
  - Check `length >= 0 && offset + length <= end` before slicing any length-delimited field; cap recursive nesting depth at `16`.
  - Support **both** packed (`wireType 2`, requiring `length % 8 === 0`) and unpacked (`wireType 1`) encodings for `HistogramDataPoint.bucket_counts` (`repeated fixed64`) and `explicit_bounds` (`repeated double`).
  - Decode `NumberDataPoint.as_int` as **`sfixed64`** (`DataView.getBigInt64(offset, true)`).
  - Decode `AnyValue.int_value` as signed 64-bit two's-complement varint via `BigInt.asIntN(64, v)`. `src/otlp-proto.ts` MUST emit canonical OTLP/JSON **decimal strings** (NOT JS numbers) for ALL 64-bit integer fields (`intValue`, `asInt`, `count`, `bucketCounts`, `timeUnixNano`, `startTimeUnixNano`, `endTimeUnixNano`) so `JSON.stringify` in `point_id` never throws `TypeError` or loses precision, and MUST canonicalize `point.attributes` presence (`undefined` when empty, with `src/otlp.ts` normalizing empty/omitted `point.attributes` identically before hashing `point_id`) to guarantee cross-transport `point_id` parity with OTLP/JSON.
  - Decode 64-bit timestamps with `DataView.getBigUint64(offset, true)` and compute span `duration_ms` via **`BigInt` subtraction** (`Number(endNs - startNs) / 1e6`) across **both** JSON and protobuf paths (avoiding IEEE-754 nanosecond rounding).
  - Convert binary `trace_id` (16 bytes), `span_id` (8 bytes), and `parent_span_id` (8 bytes) to lowercase hex; drop spans with all-zero `trace_id` or `span_id`.
  - Skip unknown fields boundedly; abort with `413` once numeric batch caps are exceeded (**10,000 metric data points** or **2,000 spans** for OIDC/CF 4 MiB batches; **64 spans** for public).
- Supports **both** uncompressed `application/x-protobuf` (`identity`, sent by `cuenv`'s `opentelemetry-otlp 0.33.1` with `http-proto` and no `gzip-http`) and `Content-Encoding: gzip`. Returns `200` with `Content-Type: application/x-protobuf` and empty `Uint8Array(0)` (or `application/json` `{}`).

### Streaming Gzip Bomb Guard (`src/envelope.ts`)

- Never trust `content-length` as an upper bound (use it only for fast-fail `413` when present and `> maxCompressed`).
- Pipe `request.body` through a compressed-byte counting `TransformStream` into `DecompressionStream("gzip")`, tracking an explicit `compressedOverflow` boolean outside the stream so a `workerd`-wrapped `TypeError` or cancellation error ALWAYS maps back to `Reject(413)` (never `400`) and emits no unhandled stream rejections.
- Accumulate unpacked chunks incrementally up to `maxUnpacked` (no eager 4 MiB allocation); cancel readers immediately upon overflow and return `413`.

### Cloudflare Workers Native OTLP Allowlist & Head-Sampling Trade-Off

- Replace the denylist with a **dedicated allowlist builder bypassing `safeAttributes()`** when `authMode === "cf-otlp"` (so `network.protocol.name` is not dropped by `sensitiveKey = /name$/i`):
  - Retain only: `http.request.method`, `http.method`, `http.response.status_code`, `http.status_code`, `url.scheme`, `network.protocol.name`, `network.protocol.version`, `cloud.provider`, `cloud.platform`, `faas.trigger`, `faas.invocation_id`, `cloudflare.ray_id`, `cloudflare.outcome`, `cloudflare.binding.type`, `db.system`, `rpc.system`, `rpc.service`, `rpc.method`.
  - Validate opaque IDs (`faas.invocation_id`, `cloudflare.ray_id`) with bounded regexes (`^[A-Za-z0-9-]{8,64}$`) instead of `scrubText()` (so 32-hex IDs are not mangled to `"[hex]"`); run `url.path` and `http.route` through `templatePath()` (deriving `url.path` from `url.full`/`http.url` on `fetch` subrequest spans when absent and discarding the raw URL); scrub all other allowed string values with `scrubText(..., 256)`.
  - Apply an explicit allowlist to `span.events[].attributes` on `cf-otlp` (retaining only `exception.type` via bounded identifier regex and scrubbed `exception.message`, never falling back to denylist `safe()`).
  - Everything else — including `http.request.header.cf-connecting-ip`, `http.request.header.x-forwarded-for`, `http.request.header.referer`, `db.statement`, `kv.key`, `r2.key`, `url.query`, `client.address`, `network.peer.address`, and `net.peer.ip` — is dropped by default.
- Resource attribution: `service` from `resource.attributes["service.name"]`; `release` from `cloudflare.script_version.id ?? faas.version ?? service.version` (verified against a real captured Cloudflare Workers Traces OTLP export fixture in Gate 2).
- `star-catcher` migration: once the live Basin staging correlation proof succeeds at `head_sampling_rate: 1.0`, retire `star-catcher`'s `grafana-traces` and `grafana-logs` destinations (`observability.traces.destinations: ["basin-traces"]`, `persist: false`; `observability.logs.destinations: []`).
- **Head-sampling coverage trade-off:** Cloudflare Workers traces are head-sampled before handler execution. At `head_sampling_rate: 0.1` (HTTP) or `0.01`-`0.05` (edge), 90%-99% of Worker exceptions will have no span in `telemetry.spans` (unlike Tartan's tail-sampled failed traces). Operators accepting this trade-off keep Workers Traces billing bounded while still linking sampled errors via `trace_id`; higher sampling or the Sentry `transaction` fallback over `TELEMETRY` (`tracesSampleRate: 0.1`) remains available if full error-trace coverage is required.

### Collector Self-Observability

- `wrangler.jsonc` SHALL **set** (not "keep", since `main` currently disables traces):
  - `"observability": { "enabled": true, "logs": { "enabled": true, "persist": true, "invocation_logs": false, "destinations": [] }, "traces": { "enabled": true, "persist": true, "head_sampling_rate": 0.05, "destinations": [] }, "issues": { "enabled": true } }`
  - Setting `head_sampling_rate: 0.05` avoids 100% persisted-trace billing amplification during traffic floods.
- **No self-binding:** `telemetry-collector` SHALL NOT declare a `TELEMETRY` binding, wrap handlers with `withTelemetry`, or target `telemetry.rawkode.tools`.
- **Diagnostic logs:** Emit structured JSON (`surface`, `signal`, `project`, `status`, `reason`, `rows`, `dropped`, `duration_ms`). Every `401` and `403` rejection MUST log `project: "unknown"` (never untrusted caller `service.name` or `:id`). Never log bodies, auth headers, tokens, public keys, cookies, or raw IPs.
- **`GET /status`:** Returns `Content-Type: application/json` and `Cache-Control: no-store` with `200 {"status":"ok"}` or `503 {"status":"degraded"}`. Always checks the 5 core bindings (`ERRORS`, `LOGS`, `METRICS`, `SPANS`, `QUOTA`); conditionally checks `PUBLIC_IP_QUOTA`, `PUBLIC_IP_GLOBAL_QUOTA`, `PUBLIC_PROJECT_QUOTA`, and non-empty `IP_HASH_SALT` **when `PUBLIC_PROJECTS` is non-empty** (avoiding permanent `503` during Phases 2-3 before Phase 4 adds those bindings); and conditionally checks valid `CF_OTLP_TOKENS` JSON array **when `CF_WORKER_PROJECTS` is non-empty**. Reveals no binding names or secret values. Non-`GET` returns `405`.
- **External monitoring:** Add `"telemetry.rawkode.tools"` to root `tartan.cue` `environments.monitoring.hosts` and add a standalone project `tools/telemetry-collector-monitor/` (plain `bun monitor.ts`, **no `flake.nix`**, matching `tools/website-deploy-monitor/env.cue` because the `monitoring` environment cannot fetch Nix flake inputs).

### Source Maps & Native Debug Symbols (`rawkode-telemetry-symbols`)

- Private R2 bucket `rawkode-telemetry-symbols` in `projects/rawkode.tools/observability-collector/infrastructure.cue` using `cloudflare_r2_bucket` + `cloudflare_r2_bucket_lifecycle` (180-day expiry, matching `telemetry.errors`). Infisical folder `/projects/rawkode-tools/telemetry-symbols` added in `infrastructure/bootstrap/infrastructure.cue`. `rawkode-analytics` MUST NEVER receive an R2 lifecycle rule.
- Object key layout: `js/<project>/<release>/<debug_id>.map.gz` (`sourcesContent` stripped prior to upload) and `native/<project>/<release>/<debug_id>.sym.gz` (Breakpad `.sym` built with `--remap-path-prefix`).
- **Native ASLR normalization:** `errorRow()` matches raw `instruction_addr` against `[image_addr, image_addr + image_size)` in `debug_meta.images` using `BigInt` and stores relative hex offset **`rel_addr`** (`^0x[0-9a-f]{1,16}$`) alongside lowercase `debug_id` — never storing randomized ASLR virtual addresses.
- **JS `debug_meta` resolution before scrubbing:** `packages/worker-telemetry` `scrubEvent()` resolves and attaches validated lowercase `frame.debug_id` from `debug_meta.images[].code_file` against raw `frame.abs_path` / `frame.filename` **before** `templatePath` or deleting `abs_path`, and then **deletes `event.debug_meta`** so raw local `code_file` paths never cross the wire. Collector `errorRow()` resolves `debug_id` from `debug_meta.images` (native `image_addr` range or JS `code_file` before `templatePath`) **or** accepts an already-attached `frame.debug_id` (always re-validated against the strict non-zero lowercase `debug_id` regex).
- **Strict key segment validation:** `release` matches `^[A-Za-z0-9][A-Za-z0-9._@+-]{0,63}$` (rejecting `..`); `debug_id` normalizes to lowercase and matches a non-zero UUID (optional `-<hex_age>` Breakpad suffix) or 16-64 non-zero hex chars (`^[0-9a-f]{16,64}$`). `tools/symbolicate` re-validates every segment (`kind`, `project`, `release`, `debug_id`) before issuing R2 `GetObject`.
- **Workspace/CLI location:** Bun/TS CLI at `projects/rawkode.tools/telemetry-collector/tools/symbolicate/` (using `@jridgewell/trace-mapping` + lightweight Breakpad `.sym` binary-search parser), wired into `env.cue` `test` inputs and `package.json`. Workers also enable `upload_source_maps: true`.

### HTTP Status Code Contract

| Status | Meaning | `Retry-After` | Retryable? |
| --- | --- | --- | --- |
| `200` | OTLP batch accepted (`{}` JSON or empty `application/x-protobuf`; also empty `{}`/`{"resourceSpans": []}` `cf-otlp` handshake, authenticated all-unlisted `cf-otlp` batches dropped with zero rows written, and healthy `/status`) | — | — |
| `202` | Sentry envelope accepted (`Content-Type: application/json`, `{"id":"<event_id>"}` on HTTP; empty on binding) | — | — |
| `204` | Valid unauthenticated browser CORS `OPTIONS` preflight (exact `Origin` echoed) | — | — |
| `400` | Malformed envelope, JSON, proto3 (wire `3`/`4`/`6`/`7`, field `0`, truncated/overflow varint, invalid UTF-8, depth > 16), gzip stream, or conflicting header/event `event_id` | — | No |
| `401` | Missing, invalid, expired, wrong-audience, revoked, conflicting auth headers, or public key on `/api/1/envelope/` | — | No |
| `403` | Valid credential lacking signal, wrong `:id`, disallowed `Origin`, `Origin` on non-browser key, or missing `cf-connecting-ip` | — | No |
| `404` | Unknown path (including `/v1/logs` on public host) | — | No |
| `405` | Disallowed HTTP method (`GET` on `/status`, `POST`/`OPTIONS` on CORS routes, `POST` elsewhere) | — | No |
| `413` | Compressed/unpacked body, frame/item/span/point/attr/event/dropped count over cap (including `TransformStream` gzip bomb overflow) | — | No |
| `415` | Unsupported `content-type` or `content-encoding` | — | No |
| `422` | Validly framed envelope with zero storable rows (only dropped items or invalid/missing `event_id`) | — | No |
| `429` | Per-IP, global-IP, or per-project rate limit exceeded | `60` | Yes |
| `503` | Missing binding/secret (`IP_HASH_SALT`, invalid `CF_OTLP_TOKENS`), downstream send failure, or degraded `/status` | `60` | Yes |

## Threat & Abuse Model

| Threat | Attack Vector | Mitigation | Verification |
| --- | --- | --- | --- |
| Public key extraction / multi-colo flood | Shipped key copied and flooded across projects/colos | Non-secret; `errors`/`traces` only; `PUBLIC_IP_QUOTA` + `PUBLIC_IP_GLOBAL_QUOTA` + `PUBLIC_PROJECT_QUOTA`; Free/Pro IP-only WAF rule (30 req/10s/IP); instant revocation; no shared `project` labels | Unit + workerd refusal tests |
| Gzip decompression bomb | Tiny gzip body expands past limits or `content-length` spoofed | Counting `TransformStream` -> `DecompressionStream` with `overflowed` flag mapping to `Reject(413)`, incremental chunk accumulation, never trust `content-length`, clean cancel | Unit + fuzz + workerd tests |
| Protobuf parser DoS | Packed/unpacked traps, field `0`, 10th-byte overflow, invalid UTF-8, depth > 16 | Static zero-`eval` proto3 decoder with strict checks, item caps (`10k` points / `2k` spans / `64` public), JSON-safe `BigInt` normalization | Unit + cross-encoder + fuzz |
| Cross-project spoofing / trace pollution | Untrusted caller submits trusted `project` or collides `trace_id` | Non-overlapping `project` labels, reserved `:id="1"`, per-`resourceSpans` CF allowlist, `(project, trace_id)` query scoping | Unit + property + SQL check |
| Native ASLR leakage & R2 key traversal | Raw virtual addr stored; `release: ".."` or `debug_id: "---..."` | Relative `rel_addr = instruction_addr - image_addr`, strict `release` (no `..`) and non-zero `debug_id`, re-validation in `tools/symbolicate` | Unit + property R2 key test |
| CF span PII leakage | `http.request.header.cf-connecting-ip`, `db.statement`, `kv.key`, `r2.key` | Explicit `CF_ALLOWED_SPAN_ATTRS` allowlist; derive `url.path` via `templatePath`; drop everything else | Unit + real CF fixture + workerd |
| Browser CORS / CSRF / preflight breakage | Forged cross-site POST or preflight carrying no auth header | Unauth `OPTIONS` exact-origin check on both routes, exact CORS headers on `204` and `POST`, `403` on non-browser `Origin` | Unit + workerd CORS tests |
| ReDoS & scrubber bypass | Crafted 64 KiB string stalls regex engine; seeded PII in logs | `< 50 ms` ReDoS ceiling on 64 KiB adversarial input, double scrubbing, log-capture zero-PII tests, `project: "unknown"` on `401`/`403` | Fuzz + property + log-capture |
| Self-observability flood / recursion | Flood causes 100% persisted traces or collector sends to self | `head_sampling_rate: 0.05`, `observability.issues: { enabled: true }`, no `TELEMETRY`/self-destination, `/status` + standalone monitor | Config assertion in `test/e2e.mjs` |

## Rate Limits, Payload Caps, and Quotas

### Payload & Item Caps

| Limit | Worker Binding | OIDC Error Intake | Public Error Intake | OIDC OTLP (JSON/Proto) | CF Native OTLP (JSON) | Public OTLP Traces |
| --- | --- | --- | --- | --- | --- | --- |
| Compressed bytes | identity only (`415`) | 256 KiB | 64 KiB | 4 MiB | 4 MiB | 128 KiB |
| Unpacked bytes | 256 KiB | 256 KiB | 64 KiB | 4 MiB | 4 MiB | 256 KiB |
| Items per request | 1 event, 200 logs | 1 event, 0 logs | 1 event, 0 logs | 10,000 metric pts / 2,000 spans | 2,000 spans | 64 spans |
| Frames / Attrs / Events | 50 frames | 50 frames | 30 frames | 32 attrs, 8 events/span | 32 attrs, 8 events/span | 16 attrs, 4 events/span |
| Dropped envelope items | 15 | 15 | 5 | — | — | — |
| Protobuf nesting depth | — | — | — | 16 | — | 16 |

### Rate-Limit Bindings (`wrangler.jsonc`) & WAF Baseline

| Binding / Layer | `namespace_id` | Default Limit | Key Format | Applies To |
| --- | --- | --- | --- | --- |
| `QUOTA` (existing) | `"20260101"` | 300 / 60s per colo | `<project>`, `otlp:<project>`, `oidc-errors:<project>`, `cf-otlp:ingest` | Worker binding, OIDC, CF native |
| `PUBLIC_IP_QUOTA` (new) | `"20260102"` | 10 / 60s per colo | `ip:<sha256_prefix(IP_HASH_SALT, ip)>:<project>:<signal>` | Public errors & traces |
| `PUBLIC_PROJECT_QUOTA` (new) | `"20260103"` | 60 / 60s per colo | `pub:<project>:<signal>` | Public errors & traces |
| `PUBLIC_IP_GLOBAL_QUOTA` (new) | `"20260104"` | 20 / 60s per colo | `ipg:<sha256_prefix(IP_HASH_SALT, ip)>` | All public projects & signals combined |
| Cloudflare WAF (Free/Pro baseline) | Account zone rule | 30 req / 10s per IP | IP-only on `telemetry.rawkode.tools` (`/api/*`, `/v1/traces`) | Public edge defense-in-depth |

All four `namespace_id` values MUST be unique. Missing `IP_HASH_SALT` returns `503`; missing `cf-connecting-ip` on public-key routes returns `403`. Durable Object global limiters or paid header-scoped WAF rules remain an explicit owner trade-off if multi-colo Basin write exposure needs tighter global enforcement.

## Basin Schema & Pipeline Implications

- **`telemetry.spans`, `telemetry.metrics`, `telemetry.logs`:** Zero schema changes required.
- **`telemetry.errors` (19 columns, deployed BEFORE first live write):** Add optional `span_id` (string), `service` (string), and nullable `http_status` (`INT`, via `CAST(NULLIF(json_get_str(value, 'http_status'), '') AS INT)`) to `basin/telemetry_errors.sql` and `ErrorRow`, and allowlist `platform` instead of hardcoding `"javascript"`. Keep `debug_id` and ASLR-relative `rel_addr` inside the existing `frames` JSON column. Because `telemetry.errors` is empty/uncreated on `main`, updating `telemetry_errors.sql` **before** running the Star Catcher staging probe creates the table cleanly at 19 columns with zero sink replacement or `errors_v2` risk.
- **Query scoping:** Update `basin/queries.sql` trace lookups (`WHERE trace_id = ...`) to filter by `(project, trace_id)` so untrusted public-key traces cannot pollute another project's trace view.
- **Retention & R2 separation:** `telemetry.*` retention is unchanged (errors 180d, logs 7d, metrics 90d, spans 14d, daily summaries 5y). `rawkode-analytics` MUST NEVER have an R2 lifecycle rule. Symbol artifacts live exclusively in `rawkode-telemetry-symbols` (180d `cloudflare_r2_bucket_lifecycle`).
- **Deduplication:** Preserve at-least-once semantics on `event_id`, `log_id`, `point_id`, and `(trace_id, span_id)`. Reject all-zero IDs.

## Verification Strategy

All CI verification runs locally without production credentials:

1. **Unit tests (`bun test` across BOTH `packages/worker-telemetry` and `projects/rawkode.tools/telemetry-collector`):**
   - All 4 auth modes, mutually exclusive header checks, reserved `:id="1"`, non-overlapping `project` labels, key rotation/revocation, unauthenticated `OPTIONS` preflights and `POST` CORS headers, envelope `Content-Type`/`Content-Encoding`, `event_id` precedence & 36-char UUID normalization, empty `fingerprint: []` rejection, `http_status` `100..599`.
   - `withTelemetry` omits both `tracesSampleRate` and `tracesSampler` and preserves `contexts.trace`; `scrubEvent` resolves JS `debug_meta.images[].code_file` before `templatePath`.
   - Real Rust trait/closure/generic and JS async/anonymous `frames.fn` preservation, native ASLR `rel_addr` subtraction, strict `release` (no `..`) and lowercase `debug_id` validation, `tools/symbolicate` R2 key re-validation and missing-artifact fallback.
   - **Canonical cross-encoder OTLP protobuf parity:** encode canonical OTLP protobuf messages via an independent schema-driven encoder (or captured `cuenv` `opentelemetry-otlp 0.33.1` binary fixture, both uncompressed and gzipped) covering packed & unpacked `fixed64`/`double`, `sfixed64`, negative signed `AnyValue.int_value`, decimal-string 64-bit integer emission, and canonicalized `point.attributes` presence, and assert identical `spanRows`/`metricRows` output and `point_id` parity vs. OTLP/JSON (including `BigInt` span `duration_ms`).
   - Two-phase `cf-otlp` empty handshake `{"resourceSpans": []}`, mixed listed/unlisted batches, explicit `CF_ALLOWED_SPAN_ATTRS` allowlist against a captured real CF OTLP export fixture, fail-closed `IP_HASH_SALT`/`cf-connecting-ip`, `/status` (`Cache-Control: no-store`), and diagnostic log-capture assertions (`project: "unknown"` on `401`/`403`, zero PII/tokens/IPs).
2. **Fuzz tests (deterministic seed logged; `>= 1,000` mutations per target + regression corpus):**
   - Sentry envelope framing, OTLP JSON & protobuf binary decoders (field `0`, wire `3`/`4`/`6`/`7`, truncated varints, 10th-byte overflow, packed `length % 8 !== 0`, invalid UTF-8, depth > 16, huge lengths, zero IDs), gzip `TransformStream` `Reject(413)` preservation, and `scrubText`/`templatePath`/`safeAttributes` with a **`< 50 ms` ReDoS latency ceiling on 64 KiB adversarial input**.
3. **Property-based tests (`fast-check`, `numRuns >= 200`, seed logged):**
   - (1) Strict row allowlist invariant across all 4 row builders; (2) deduplication idempotency (`event_id`, `log_id`, `point_id`, `trace_id`+`span_id`); (3) URL path templating invariant; (4) zero-PII invariant across seeded emails, IPv4/IPv6, JWTs, bearer/API tokens, cookies, and passwords in rows **and captured diagnostic logs**; (5) **JSON-vs-protobuf equivalence** for generated spans and metrics; (6) **R2 symbol key safety** (zero `..`, `/`, `\`, control chars, or invalid `debug_id` passes validation).
4. **Executable acceptance & integration tests (`workerd` + disposable SQLite PyIceberg catalog):**
   - Real `@rawkodeacademy/worker-telemetry` + unmodified `star-catcher` (thrown via stubbed `outboundService` invalid JSON / network failure) + real `telemetry-collector` → 19-column `telemetry.errors` and `telemetry.logs` with captured diagnostic log zero-PII check.
   - Real-shaped `cf-otlp` handshake, mixed batch, explicit allowlist scrubbing, and `trace_id` correlation.
   - Uncompressed `cuenv` `application/x-protobuf` + public key → `telemetry.spans`; browser `OPTIONS` + `POST` CORS → `telemetry.errors` and `telemetry.spans`; external OIDC (`tartan-errors` dedicated `sub`) → `telemetry.errors` (`http_status: 502`, `span_id`, `service`, Rust `frames.fn`) joined to `telemetry.spans`.
   - Adversarial refusals (forged, revoked, conflicting auth, `:id="1"` public key, `/v1/metrics` public key, `/v1/logs` `404`, disallowed `Origin`, missing `cf-connecting-ip`, missing `IP_HASH_SALT`, chunked/gzip bomb `413`, all 3 public quotas `429` + `Retry-After: 60`, missing bindings `503`).
   - Update `basin/test_retention.py` to test the full **19-column** `telemetry.errors` Arrow schema; validate `basin/queries.sql` column names and `(project, trace_id)` scoping via static column-contract check (or DuckDB when installed in `flake.nix`).

## Rollout and Rollback

1. **Phase 1 — 19-column schema + Star Catcher proof:** Evolve `basin/telemetry_errors.sql` and `src/rows.ts` (19 columns, `platform`, `release`, `frames.fn`, `rel_addr`, JS `debug_meta` in `scrubEvent` + `errorRow`) while `telemetry.errors` is empty/uncreated; extend `test/e2e.mjs` (stubbed invalid JSON / network rejection on `star-catcher`); deploy schema; run ephemeral live `star-catcher` `staging` probe confirming all 19 columns + zero PII + disabled stream HTTP endpoints; remove probe and record evidence in issue `#1`.
2. **Phase 2 — Self-observability & monitoring:** Enable `observability.logs` (`invocation_logs: false`), `observability.traces` (`head_sampling_rate: 0.05`), `observability.issues` (`enabled: true`), `GET /status` (`Cache-Control: no-store`, 5 core bindings always; public quotas + `IP_HASH_SALT` gated on non-empty `PUBLIC_PROJECTS`; `CF_OTLP_TOKENS` gated on non-empty `CF_WORKER_PROJECTS`), `project: "unknown"` on `401`/`403`, Cloudflare alerts, `"telemetry.rawkode.tools"` in `tartan.cue` `environments.monitoring.hosts`, and standalone `tools/telemetry-collector-monitor/`.
3. **Phase 3 — External OIDC error intake (`tartan#118`):** Add dedicated `tartan-errors` issuer entry (`signals: ["errors"]`), deploy `POST /api/1/envelope/`, verify `tartan#118` staging `502` + `(trace_id, span_id)` join + Rust stack frames + zero PII + trigger removal. (`PUBLIC_PROJECTS` remains empty, so `GET /status` stays `200`.)
4. **Phase 4 — Streaming `read()`, proto3 decoder & public-key intake:** Ship hardened `read()`, complete `src/otlp-proto.ts`, `PUBLIC_PROJECTS` (`^(?:[2-9]|[1-9]\d+)$`, `^[a-z0-9]{32}$`), all 3 public rate-limit bindings + `IP_HASH_SALT` (activating their `GET /status` checks once `PUBLIC_PROJECTS` is non-empty) + Free/Pro IP-only WAF rule, unauth `OPTIONS` + `POST` CORS, and verify uncompressed `cuenv` protobuf and browser staging reports.
5. **Phase 5 — Cloudflare Workers native OTLP traces:** Ship two-phase `cf-otlp` + `CF_ALLOWED_SPAN_ATTRS`, omit `tracesSampleRate`/`tracesSampler` in `packages/worker-telemetry`, provision `basin-traces` (verify empty handshake), run live `star-catcher` staging correlation proof (`head_sampling_rate: 1.0` joining `telemetry.errors.trace_id` to `telemetry.spans.trace_id`), then retire `star-catcher`'s `grafana-traces`/`grafana-logs` destinations.
6. **Phase 6 — Symbols, queries & docs:** Provision `rawkode-telemetry-symbols` (`cloudflare_r2_bucket_lifecycle` 180d) + `infrastructure/bootstrap` folder `/projects/rawkode-tools/telemetry-symbols`, ship CI uploader + `projects/rawkode.tools/telemetry-collector/tools/symbolicate/`, scope `basin/queries.sql` by `(project, trace_id)`, enable `upload_source_maps: true`, reconcile PR `#289` if archived, and update `README.md`.

**Rollback:** Set `active: false` on public keys or remove the dedicated `tartan-errors` issuer entry to cut off callers immediately; detach `destinations: ["basin-traces"]` per Worker (re-attaching `grafana-*` if needed); revert collector deploy safely without altering Basin streams or historical Iceberg snapshots. If Cloudflare blocks same-account Worker custom-domain export during Phase 5 handshake, fall back to Sentry `transaction` items over `TELEMETRY` (`tracesSampleRate: 0.1`).

## Alternatives Considered

- **Probe `telemetry.errors` on 16 columns first (rejected in Round 1):** Creates an immutable 16-column Iceberg table and triggers sink-immutability / `errors_v2` risk. Evolving first while empty avoids it entirely.
- **9-key denylist over `safeAttributes()` for CF traces (rejected in Round 1):** Leaks CF headers (`cf-connecting-ip`, `x-forwarded-for`, `referer`), `db.statement`, `kv.key`, and `r2.key`. Replaced with an explicit allowlist.
- **Sentry SDK transactions over `TELEMETRY` (retained fallback):** Higher Worker CPU cost and misses platform spans, but keeps zero static secrets and 100% error-span coverage if head sampling or same-account export proves unacceptable.
- **Durable Object global limiter / paid WAF header rules (owner trade-off):** Stronger multi-colo spend cap than per-colo `ratelimits` + Free/Pro IP-only WAF, at extra DO cost/latency/state or paid Cloudflare tier.
- **Inline synchronous Worker symbolication / Tail Worker external SaaS / OTLP `/v1/logs`:** Rejected for edge memory/CPU risk, extra infrastructure/SaaS dependency, and unbounded storage/PII exposure respectively.
