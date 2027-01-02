# Telemetry collector

Errors and traces from Cloudflare Workers, external OIDC services (Tartan and `rawkode.cloud`),
installed apps/CLIs (`cuenv`, desktop, mobile), and browsers, plus Worker logs and external OTLP
metrics. Data lands in Basin (R2 Iceberg) in the `telemetry` namespace of `rawkode-analytics`.
Errors are kept 180 days, logs 7, metrics 90, spans 14, and daily metric summaries 5 years.

The lake's streams, sinks, pipelines, catalog tokens, and the separate private symbol bucket
(`rawkode-telemetry-symbols`, 180-day expiry) live in `../observability-collector/infrastructure.cue`.
`infrastructure/bootstrap/infrastructure.cue` creates the Infisical folders. This project is the
collector Worker, the Basin retention/summary jobs, and the read-time `tools/symbolicate` CLI.

```text
  Cloudflare Worker (@rawkodeacademy/worker-telemetry, omits tracesSampleRate/tracesSampler)
     ├── TELEMETRY service binding (props.project) ──► Ingest (private)   [errors + logs]
     └── CF Workers Observability OTLP/JSON ─────────► telemetry.rawkode.tools/v1/traces
         (X-CF-Telemetry-Token + cf-otlp:ingest + per-resourceSpans CF_WORKER_PROJECTS)

  External OIDC Service (Tartan, rawkode.cloud)
     ├── Bearer OIDC JWT (dedicated sub, "errors") ──► /api/1/envelope/   [errors only]
     └── Bearer OIDC JWT (JSON or proto, id/gzip)  ──► /v1/{metrics,traces}

  Installed App / CLI (cuenv, desktop, mobile) & Browser
     ├── OPTIONS (unauth, exact Origin CORS) ────────► /api/:id/envelope/ & /v1/traces (204)
     ├── X-Sentry-Auth / ?sentry_key= (:id >= 2) ────► /api/:id/envelope/ [errors only]
     └── X-Telemetry-Key (JSON/proto, id/gzip) ──────► /v1/traces         [traces only]

                              │
    Auth / Origin / CORS ─► Rate Limits (QUOTA | PUBLIC_IP / GLOBAL / PROJECT) ─► Streaming Cap
                              │
         Decode (Envelope / JSON / Proto3) ─► Allowlist ─► Double Scrub
                              │
         ERRORS (19 cols) / LOGS / METRICS / SPANS ─► Basin Iceberg (telemetry.*)

  CI Uploads (sourcesContent stripped, --remap-path-prefix)
     └── private R2: rawkode-telemetry-symbols (180-day lifecycle, no r2.dev domain)
  Operators (read-time Bun/TS CLI)
     └── bun run symbolicate resolve (re-validates every R2 key segment)

  Self-Observability (no TELEMETRY binding, no withTelemetry, no basin-traces):
     collector ──► CF Logs + Traces (head_sampling_rate: 0.05) + Issues (persist: true, destinations: [])
     tools/telemetry-collector-monitor (plain bun monitor.ts) ──► GET telemetry.rawkode.tools/status
```

## Auth modes, limits, and HTTP status contract

Every request enters exactly one auth mode determined by entrypoint, path, and credential header.
Failed credentials never fall back across modes, and sending more than one auth header returns
`401` (`conflicting_auth`). `PUBLIC_PROJECTS[].project` labels must never overlap any project in
`OTLP_ISSUERS` or `CF_WORKER_PROJECTS`.

| Surface / Path | Auth mode | Limits & caps | Rate limit binding | Signals |
| --- | --- | --- | --- | --- |
| Private `Ingest` `/api/1/envelope/` | Service binding (`props.project`) | `identity` only, 256 KiB, 1 event, 200 logs, 50 frames | `QUOTA` (`<project>`) | Errors + logs |
| Public `POST /api/1/envelope/` | OIDC JWT (`signals: ["errors"]`, dedicated `sub`) | `identity`/`gzip`, 256 KiB, 1 event, 50 frames, 15 dropped | `QUOTA` (`oidc-errors:<project>`) | Errors only (`log` items dropped) |
| Public `POST /api/:id/envelope/` (`:id >= 2`) | Public key (`^[a-z0-9]{32}$`, `X-Sentry-Auth` or `?sentry_key=`) | `identity`/`gzip`, 64 KiB, 1 event, 30 frames, 5 dropped | `PUBLIC_IP_GLOBAL_QUOTA`, `PUBLIC_IP_QUOTA`, `PUBLIC_PROJECT_QUOTA` | Errors only (`log` items dropped) |
| Public `OPTIONS /api/:id/envelope/` (`:id >= 2`) | Unauth CORS preflight | Exact `Origin` match (`allow_browser: true` + `"errors"`) | — | Preflight (`204`) |
| Public `POST /v1/traces` | OIDC JWT (`signals: ["traces"]`) | JSON or proto3, `identity`/`gzip`, 4 MiB, 2,000 spans | `QUOTA` (`otlp:<project>`) | Traces |
| Public `POST /v1/traces` | `cf-otlp` (`X-CF-Telemetry-Token`, 1–2 secret rotation) | JSON only, `identity`/`gzip`, 4 MiB, 2,000 spans (empty `{}`/`{"resourceSpans": []}` and all-unlisted batches drop unlisted spans and return `200 {}`) | `QUOTA` (`cf-otlp:ingest`) | Traces |
| Public `POST /v1/traces` | Public key (`X-Telemetry-Key`) | JSON or proto3, `identity`/`gzip`, 128 KiB compressed / 256 KiB unpacked, 64 spans, 16 attrs, 4 events | `PUBLIC_IP_GLOBAL_QUOTA`, `PUBLIC_IP_QUOTA`, `PUBLIC_PROJECT_QUOTA` | Traces |
| Public `OPTIONS /v1/traces` | Unauth CORS preflight | Exact `Origin` match across union of `allow_browser: true` + `"traces"` entries | — | Preflight (`204`) |
| Public `POST /v1/metrics` | OIDC JWT (`signals: ["metrics"]`) | JSON or proto3, `identity`/`gzip`, 4 MiB, 10,000 points | `QUOTA` (`otlp:<project>`) | Metrics (valid active `X-Telemetry-Key` / `cf-otlp` → `403`; invalid/revoked → `401`) |
| Public `POST /v1/logs` | Refused | — | — | None (`404`) |
| Public `GET /status` | Unauth minimal probe | `Cache-Control: no-store` | — | `200 {"status":"ok"}` / `503 {"status":"degraded"}` |

Default rate limits (`wrangler.jsonc`, per colo):

- `QUOTA` (`namespace_id: "20260101"`): `300 / 60s`
- `PUBLIC_IP_QUOTA` (`namespace_id: "20260102"`): `10 / 60s` keyed by `ip:<sha256_prefix(IP_HASH_SALT, ip)>:<project>:<signal>`
- `PUBLIC_PROJECT_QUOTA` (`namespace_id: "20260103"`): `60 / 60s` keyed by `pub:<project>:<signal>`
- `PUBLIC_IP_GLOBAL_QUOTA` (`namespace_id: "20260104"`): `20 / 60s` keyed by `ipg:<sha256_prefix(IP_HASH_SALT, ip)>`
- Cloudflare WAF baseline (Free/Pro): IP-only rule at `30 req / 10s / IP` on `telemetry.rawkode.tools` (`/api/*`, `/v1/traces`).

HTTP status codes:

- `200`: OTLP accepted (`{}` JSON or empty `application/x-protobuf`), empty `{}`/`{"resourceSpans": []}` `cf-otlp` handshake, authenticated all-unlisted `cf-otlp` batches (dropped with zero rows written), healthy `/status`.
- `202`: Sentry envelope accepted (`Content-Type: application/json`, `{"id":"<event_id>"}` on HTTP; empty body on binding).
- `204`: Valid unauthenticated `OPTIONS` CORS preflight (exact `Origin` echoed, `Vary: Origin`, `Access-Control-Max-Age: 600`).
- `400`: Malformed envelope, JSON, proto3 wire input (field `0`, wire types `3`/`4`/`6`/`7`, truncated/overflow varints, invalid UTF-8, depth > 16), gzip stream, or conflicting `event_id`.
- `401`: Missing, invalid, expired, revoked, wrong-audience, conflicting auth headers, or public key on `/api/1/envelope/`.
- `403`: Missing signal permission, wrong `:id`, disallowed `Origin` (or `Origin` on non-browser key), or missing `cf-connecting-ip`.
- `404`: Unknown path (including `/v1/logs`), non-numeric or leading-zero `:id`.
- `405`: Disallowed HTTP method.
- `413`: Compressed/unpacked body (including gzip bombs across `TransformStream` -> `DecompressionStream`), frame/item/span/point/attr/dropped cap exceeded, or proto3 empty-merge flood.
- `415`: Unsupported `Content-Type` (envelopes allow `application/x-sentry-envelope`, `text/plain`, or absent; OTLP allows `application/json` or `application/x-protobuf`; `cf-otlp` allows `application/json` only) or `Content-Encoding` (`identity`/`gzip`).
- `422`: Validly framed envelope with zero storable rows (e.g. log-only HTTP envelope or invalid/missing `event_id`).
- `429` / `503`: Rate limited or unavailable (missing binding/`IP_HASH_SALT`, invalid `CF_OTLP_TOKENS`, sink failure, degraded `/status`). Always includes `Retry-After: 60`.

## Wiring each project kind

Public HTTP endpoints below are served from `https://telemetry.rawkode.tools`.

### 1. Cloudflare Workers (errors, logs, and native `cf-otlp` traces)

1. Add `"@rawkodeacademy/worker-telemetry": "workspace:*"` in `package.json`.
2. Wrap the default export: `export default withTelemetry<Env, ExportedHandler<Env>>({ fetch, scheduled })` with `Env extends TelemetryEnv`.
   - `buildTelemetryOptions()` intentionally **omits** both `tracesSampleRate` and `tracesSampler` so `@sentry/cloudflare` inherits Cloudflare's native invocation `trace_id`.
   - `scrubEvent()` attaches validated lowercase `frame.debug_id` from `debug_meta.images[].code_file` before `templatePath` / clearing `abs_path`, and then deletes `event.debug_meta`.
3. In `wrangler.jsonc`:

```jsonc
"upload_source_maps": true,
"version_metadata": { "binding": "CF_VERSION_METADATA" },
"services": [{
  "binding": "TELEMETRY",
  "service": "rawkode-tools-telemetry-collector",
  "entrypoint": "Ingest",
  "props": { "project": "star-catcher" }
}]
```

4. For native Workers traces (`cf-otlp`):
   - Add `"<worker-service-name>": "<basin-project>"` to `CF_WORKER_PROJECTS` in `telemetry-collector`'s `wrangler.jsonc`.
   - Provision `CF_OTLP_TOKENS` (JSON array of 1–2 high-entropy secrets for zero-downtime dual-secret rotation, verified in constant time via SHA-256 + `timingSafeEqual`).
   - Point Cloudflare's `basin-traces` OTLP/JSON destination at `https://telemetry.rawkode.tools/v1/traces` with `X-CF-Telemetry-Token`. Empty `{}` / `{"resourceSpans": []}` handshakes and authenticated all-unlisted batches (including Cloudflare's synthetic preflight test span) drop unlisted spans with zero rows written, emit an `unlisted_worker` diagnostic log (`project: "unknown"`), and return `200 {}`.
   - Configure each Worker with `observability.traces: { enabled: true, persist: false, head_sampling_rate: ..., destinations: ["basin-traces"] }`. Recommended sampling rates: `0.1` HTTP, `1.0` cron/staging, `0.01–0.05` high-volume edge.
   - **Allowlist:** `cf-otlp` bypasses `safeAttributes()` and uses an explicit allowlist preserving `network.protocol.name`, validating `faas.invocation_id`/`cloudflare.ray_id` via bounded regexes (not `[hex]`), templating `url.path`/`http.route` (deriving from `url.full` when absent), and keeping only `exception.type` and scrubbed `exception.message` on `span.events[].attributes`. Everything else (`db.statement`, `kv.key`, `r2.key`, request headers, raw URLs, client IPs) is dropped.
   - **Head-sampling trade-off & fallback:** Head sampling drops 90%–99% of HTTP Worker error spans. If full error-trace coverage is required or same-account export is blocked, fall back to Sentry `transaction` items over `TELEMETRY` (`tracesSampleRate: 0.1`).
5. **Verify:** Query `telemetry.errors` and `telemetry.spans` filtered by `(project, trace_id)` with `environment = 'staging'` (see [Checking your project's data](#checking-your-projects-data)).

### 2. External OIDC services (Tartan, `rawkode.cloud`)

There is no shared secret. Callers present an `ES256`/`RS256` JWT with `aud: "https://telemetry.rawkode.tools"` (`maxTokenAge: 24h`, `clockTolerance: 30s`) matching `OTLP_ISSUERS` (`jwks_uri` or static cluster `keys`).

```jsonc
{
  "issuer": "https://code.rawkode.academy",
  "project": "tartan",
  "subjects": ["tartan-errors"],
  "signals": ["errors"],
  "jwks_uri": "https://code.rawkode.academy/-/oidc/jwks.json"
}
```

Cluster workloads without a public `jwks_uri` can inline static JWKS via `"keys": { "keys": [...] }` instead (omitting `"signals"` defaults to `["metrics", "traces"]`).

- **Errors (`POST /api/1/envelope/`, optional trailing slash, no `3xx` redirects):**
  - Requires a **dedicated** `sub` (`tartan-errors`) whose `OTLP_ISSUERS` entry explicitly sets `signals: ["errors"]`. Existing OTLP subjects (`tartan-telemetry`, `system:serviceaccount:tartan:tartan-collector`) default to `["metrics", "traces"]` and return `403` on `/api/1/envelope/`.
  - Accepts `application/x-sentry-envelope`, `text/plain`, or absent `Content-Type`; `identity` or `gzip` up to 256 KiB. Drops `log` items (`422` if no event remains).
  - `event_id` precedence (event items only): normalizes 36-char dashed UUID or 32-hex to lowercase 32-hex (rejects all-zero). Differing valid IDs or valid paired with malformed return `400`; neither valid returns `422`.
  - Maps `contexts.service.name` → `service`, `contexts.response.status_code` (`100..599`) → nullable `http_status` (`"502"`/`""` cast to Iceberg `INT`), `contexts.trace` → `trace_id`/`span_id`, allowlisted `platform` (`javascript`, `rust`, `native`, `node`, `python`, `go`, `other`), and `release` (`^[A-Za-z0-9][A-Za-z0-9._@+-]{0,63}$`, no `..`).
  - Authenticated callers may pass `fingerprint` with 1–8 tokens (`^[A-Za-z0-9_.:/-]{1,64}$`, no `"{{ default }}"`); empty `[]` falls back to derived grouping.
  - `frames.fn` allows scrubbed printable ASCII up to 256 chars (note: `scrubText()` deterministically rewrites 40+ char snake_case identifiers to `[token]` and hex-only `::` segments to `[ip]`).
  - Returns `202` `application/json` `{"id":"<event_id>"}`. Retry `429`/`503` (after `Retry-After: 60`) with the same `event_id`.
- **Metrics & traces (`POST /v1/metrics`, `POST /v1/traces`):**
  - Accepts OTLP/HTTP `application/json` and `application/x-protobuf` (`identity` or `gzip`) up to 4 MiB unpacked (10,000 metric data points or 2,000 spans).
  - Proto3 decoding is pure static TypeScript (zero `eval`), supporting packed/unpacked `fixed64`/`double`, `sfixed64` `as_int`, signed `int64` `AnyValue.int_value`, canonical decimal strings for 64-bit integer fields, canonicalized `point.attributes` for cross-transport `point_id` parity, and `BigInt` span `duration_ms` across both JSON and protobuf.
  - Send metrics with delta temporality where appropriate (delta zero points are dropped; cumulative points are all kept). Keep only `service.name`, `service.instance.id`, `service.version`, and `deployment.environment.name` on resources.
- **Verify:** Query `telemetry.errors` joined to `telemetry.spans` using `WHERE project = 'tartan' AND trace_id = '...'` (see [Checking your project's data](#checking-your-projects-data)).

### 3. Installed apps and CLIs (`cuenv`, desktop, mobile)

Shipped keys are **non-secret and revocable** (`^[a-z0-9]{32}$`, no hyphens/underscores). Inspect `PUBLIC_PROJECTS` in `wrangler.jsonc` and pick the next unused integer `sentry_project_id >= 2` (`"1"` is reserved for binding/OIDC and `"2"` is allocated to `chinstrap`; duplicate IDs fail validation closed with `503` on public routes and `/status`), with a non-overlapping `project`, `allow_browser: false`, and `origins: []`:

```jsonc
{
  "project": "cuenv-cli",
  "sentry_project_id": "3",
  "keys": [{ "id": "cuenv-2027-01", "value": "a1b2c3d4e5f60718293a4b5c6d7e8f90", "active": true }],
  "signals": ["traces"],
  "allow_browser": false,
  "origins": []
}
```

- **Traces (`POST /v1/traces`):** Set `X-Telemetry-Key: <32-char-key>`. Supports uncompressed `application/x-protobuf` (used by `cuenv`'s `opentelemetry-otlp 0.33.1`, `http-proto` without `gzip-http`), gzipped protobuf, and JSON. Drops `service.instance.id` and `user_agent.original`. Caps at 128 KiB compressed / 256 KiB unpacked, 64 spans, 16 attrs, 4 events.
- **Errors (`POST /api/:id/envelope/`):** Set `X-Sentry-Auth: Sentry sentry_key=<32-char-key>` or `?sentry_key=<32-char-key>` (no duplicate or conflicting keys, no `Authorization` header). Ignores caller `fingerprint`, drops `log` items, caps at 64 KiB, 30 frames, 5 dropped items.
- **Key rotation & revocation:** Add the new key with `active: true`, ship the update, then set the old key's `active: false` and deploy to revoke immediately (`401 revoked_key`).

### 4. Browser apps

Use a `PUBLIC_PROJECTS` entry with `allow_browser: true` and a non-empty list of exact `https://` `origins` (never `*`):

- Unauthenticated `OPTIONS /api/:id/envelope/` and `OPTIONS /v1/traces` validate exact `Origin` and return `204` with `Access-Control-Allow-Origin: <exact Origin>`, `Vary: Origin`, `Access-Control-Allow-Methods: POST, OPTIONS`, `Access-Control-Allow-Headers: Content-Type, Content-Encoding, X-Telemetry-Key, X-Sentry-Auth`, and `Access-Control-Max-Age: 600` (`403` otherwise).
- Browser `POST` responses (`200`, `202`, `4xx`, `503`) echo `Access-Control-Allow-Origin: <exact Origin>` and `Vary: Origin` when the `Origin` is allowed. Non-browser keys (`allow_browser: false`) reject any request carrying `Origin` with `403`.
- Requires `IP_HASH_SALT` (fails closed `503` if missing) and `cf-connecting-ip` (`403` if missing).

## What is stored

Rows are rebuilt field by field from an allowlist; nothing else from the envelope or OTLP payload is kept.

| Table | Columns |
| --- | --- |
| `errors` (19 cols) | `event_id`, `project`, `environment`, `release`, `platform`, `level`, `handled`, `occurred_at`, `received_at`, `exception_type`, `exception_value` (scrubbed), `fingerprint`, `trace_id`, `span_id`, `service`, `http_status` (nullable `INT`, cast via `CAST(NULLIF(json_get_str(value, 'http_status'), '') AS INT)`), `method`, `url_path` (IDs templated, no host or query), `frames` (JSON, raw with optional `debug_id` and ASLR `rel_addr`) |
| `logs` | `log_id`, `project`, `environment`, `release`, `level`, `logged_at`, `received_at`, `message` (scrubbed), `trace_id`, `attributes` (JSON, allowlisted) |
| `metrics` | `point_id`, `project`, `service`, `instance`, `environment`, `release`, `metric`, `kind`, `unit`, `temporality`, `started_at`, `observed_at`, `received_at`, `value`, `count`, `total`, `min`, `max`, `bounds`, `buckets`, `attributes` (JSON, sorted keys) |
| `spans` | `trace_id`, `span_id`, `parent_span_id`, `project`, `service`, `instance`, `environment`, `release`, `name`, `kind`, `started_at`, `received_at`, `duration_ms` (`BigInt` precision), `status`, `status_message` (scrubbed), `attributes` (JSON), `events` (JSON, first 8 for OIDC/CF, first 4 for public) |

Rows are at least once: deduplicate on `event_id`, `log_id`, `point_id`, and `(trace_id, span_id)`.
All trace lookups in `basin/queries.sql` filter by **`(project, trace_id)`** so untrusted public-key
traces cannot pollute another project's trace view. `basin/test_retention.py` enforces both the
19-column `telemetry.errors` Arrow schema and the `(project, trace_id)` SQL query contract.

### Checking your project's data

Query the `telemetry.*` tables in the `rawkode-analytics` lake using either `rawkode-tools-mcp` or the Cloudflare Basin SQL API directly (see `basin/queries.sql` for ready-made queries):

- **Via `rawkode-tools-mcp` (`https://mcp.rawkode.tools/mcp`, OAuth scope `analytics:read`):** Call `describe_analytics` to inspect schemas or `query_analytics` with one read-only `SELECT`/`WITH` statement (up to 500 rows; backed by the read-only `BASIN_SQL_TOKEN`).
- **Via Cloudflare Basin SQL (`BASIN_SQL_TOKEN`):** `../observability-collector/infrastructure.cue` provisions the read-only `BASIN_SQL_TOKEN` into Infisical (`production`) for `/projects/rawkode-tools/observability-collector`, `/projects/rawkode-tools/mcp`, `/projects/rawkode-academy/website`, and `/projects/rawkode-academy/platform/youtube-control`. Run a scoped verification query:

```sh
SQL="SELECT event_id, project, environment, release, exception_type, trace_id, span_id, http_status
FROM telemetry.errors
WHERE project = '<project>' AND trace_id = '<trace_id>'
ORDER BY received_at DESC LIMIT 20"

curl -fsS "https://api.sql.cloudflarestorage.com/api/v1/accounts/0aeb879de8e3cdde5fb3d413025222ce/basin-sql/query/rawkode-analytics" \
  -H "Authorization: Bearer ${BASIN_SQL_TOKEN:?}" \
  -H "Content-Type: application/json" \
  --data "$(jq -n --arg query "$SQL" '{query: $query}')" \
  | jq '.result.rows // .rows // .'
```

To verify trace correlation across `telemetry.errors` and `telemetry.spans`, filter `telemetry.spans` by the same `(project, trace_id)` pair (`WHERE project = '<project>' AND trace_id = '<trace_id>'`).

To confirm synthetic non-real staging PII markers did not land in `telemetry.errors` or `telemetry.spans` for your project (expect `hits = 0` for every table):

```sql
SELECT 'errors' AS tbl, COUNT(*) AS hits
FROM telemetry.errors
WHERE project = '<project>'
  AND (exception_value LIKE '%jane.doe@example.com%' OR exception_value LIKE '%203.0.113.77%'
    OR frames LIKE '%jane.doe@example.com%' OR frames LIKE '%203.0.113.77%')
UNION ALL
SELECT 'spans' AS tbl, COUNT(*) AS hits
FROM telemetry.spans
WHERE project = '<project>'
  AND (status_message LIKE '%jane.doe@example.com%' OR attributes LIKE '%203.0.113.77%'
    OR events LIKE '%jane.doe@example.com%' OR events LIKE '%203.0.113.77%');
```

For full end-to-end read-only checks (19-column schema, correlated joins, sender-class coverage, and fail-closed zero-PII scans without passing `BASIN_SQL_TOKEN` in argv or logs), run the manual `rawkode-tools-telemetry-collector / verify` Tartan pipeline (`scripts/verify-basin.sh`).

## Source maps and native debug symbols

Stack frames stay raw in Iceberg and are resolved at read time via `tools/symbolicate`:

- **Private R2 bucket:** `rawkode-telemetry-symbols` (`../observability-collector/infrastructure.cue`), with `cloudflare_r2_managed_domain` disabled (`enabled: false`), a **180-day `cloudflare_r2_bucket_lifecycle`** expiry rule matching `telemetry.errors`, read/write bucket-scoped tokens stored in Infisical folder **`/projects/rawkode-tools/telemetry-symbols`** (`infrastructure/bootstrap/infrastructure.cue`). **`rawkode-analytics` MUST NEVER receive an R2 lifecycle rule.**
- **Object layout:**
  - `js/<project>/<release>/<debug_id>.map.gz` (`sourcesContent` stripped prior to upload; indexed `sections` stripped recursively)
  - `native/<project>/<release>/<debug_id>.sym.gz` (Breakpad `.sym`, checked for unremapped local host paths)
- **ASLR & traversal safety:** Native frames store `rel_addr = instruction_addr - image_addr` (`BigInt`), never randomized virtual addresses. `release` (`^[A-Za-z0-9][A-Za-z0-9._@+-]{0,63}$`, no `..`) and lowercase non-zero `debug_id` are re-validated before every R2 request. Missing or corrupt artifacts degrade to `unresolved` with scrubbed raw fallback frames.
- **Usage:**

```sh
# CI upload (strips sourcesContent, enforces --remap-path-prefix; pass --local-dir for offline testing)
bun run symbolicate upload \
  --kind js --project star-catcher --release 1.0.0+abc \
  --file dist/worker.js.map --remap-path-prefix /home/runner/work/=

# Operator read-time resolution (reads JSON object, JSON array, or JSONL; --local-dir for offline)
bun run symbolicate resolve --input errors.jsonl --json
```

Environment variables for live R2 access: `SYMBOLS_WRITE_ACCESS_KEY_ID` /
`SYMBOLS_WRITE_SECRET_ACCESS_KEY` (upload) and `SYMBOLS_READ_ACCESS_KEY_ID` /
`SYMBOLS_READ_SECRET_ACCESS_KEY` (resolve), with optional `R2_ENDPOINT` and `R2_BUCKET`.

## Self-observability and monitoring

- `wrangler.jsonc` sets:
  - `observability.logs`: `enabled: true`, `persist: true`, `invocation_logs: false`, `destinations: []`
  - `observability.traces`: `enabled: true`, `persist: true`, `head_sampling_rate: 0.05`, `destinations: []`
  - `observability.issues`: `enabled: true`
- **No self-binding:** `telemetry-collector` must never declare a `TELEMETRY` binding, import `withTelemetry`, or target `telemetry.rawkode.tools`.
- **`GET /status`:** Returns `200 {"status":"ok"}` or `503 {"status":"degraded"}` with `Cache-Control: no-store`. Always checks the 5 core bindings (`ERRORS`, `LOGS`, `METRICS`, `SPANS`, `QUOTA`), checks public quotas and `IP_HASH_SALT` only when `PUBLIC_PROJECTS` is non-empty, and checks valid `CF_OTLP_TOKENS` JSON (1–2 tokens) only when `CF_WORKER_PROJECTS` is non-empty. Reveals no binding names or secret values.
- **Diagnostic logs:** Structured JSON (`surface`, `signal`, `project`, `status`, `reason`, `rows`, `dropped`, `duration_ms`). Every `401`/`403` forces `project: "unknown"` and logs no bodies, headers, tokens, keys, cookies, or raw client IPs.
- **External alerting:** Standalone Tartan monitor `tools/telemetry-collector-monitor/` (plain `bun monitor.ts`, no `flake.nix`) polls `GET https://telemetry.rawkode.tools/status` (`telemetry.rawkode.tools` in root `tartan.cue` `environments.monitoring.hosts`), alongside Cloudflare Workers Issues/Log alerts and `scheduleIssues: true` on `summaries` and `retention`.

## Daily summaries

`basin/summarise.py` runs daily (the `summaries` pipeline, 02:23 UTC) and keeps one row for each UTC
day, metric and set of dimensions, for the metrics in `basin/listed.py`. They are kept
for five years, when the raw metrics are long gone. Weeks, months and quarters are worked out from
the days.

| Table | Columns |
| --- | --- |
| `metrics_daily` | day, project, service, environment, instance (servers only), metric, kind (`total`, `buckets` or `level`), unit, dimensions (JSON, sorted keys), total, busiest_hour, count, bounds and buckets (JSON arrays), min, max, count_with_min_max, lowest, highest, readings_total, readings, raw_points, computed_at |
| `metrics_days` | day, project, service, environment, hours, raw_points, state, computed_at |

- **Totals** have the day's sum in `total`, and for infrastructure the sum of the busiest hour.
- **Buckets** add up where `bounds` is the same. Estimate percentiles from the sum of the buckets, and
  never average them. `min` and `max` are incomplete unless `count_with_min_max` equals `count`.
- **Levels** have the lowest and highest of any one instance. The mean is `readings_total / readings`.
- **Missing isn't zero.** `metrics_days.hours` says in how many of the 24 hours a source sent
  anything. A day with fewer is partial.

A run recomputes every day that got raw points since the last successful run, and always the last
three, from all their raw points. It reads the rows back, compares them with the raw points and only
then marks the day `verified`. A metric that arrives in another form than the list says, or a day that
doesn't match, fails the run after the other days are done, and the next run starts from the last
success. After a change to the list, `python3 basin/summarise.py --all` computes every day again that
still has its raw points. A metric that is taken off the list keeps the rows it has, and no run changes
them. The same goes for rows of other services when a metric is narrowed to one service.

When a run names a day and a metric, that metric keeps the rows it had, and the day isn't verified. After
a repair, run `--all`, because a daily run may not come back to that day.

- **Wrong form, can't be read, or doesn't add up:** correct the metric's kind in the list, or delete the
  bad raw points.
- **A metric changed its form for good:** its older days can't be computed as the new kind. Take it off the
  list and run `--all`. Put it back with the new kind when the last day in the old form is more than three
  days ago, and don't run `--all` while raw points in the old form are left. On the day it changed, delete
  the metric's rows and its raw points in the old form.
- **Fewer raw points than its summary:** some were deleted outside these jobs. Retention holds the day.
  Bring them back, or delete the metric's rows of that day from `metrics_daily` to get a summary of the
  points that are left.

## PII

Scrubbed twice with the same rules (`packages/worker-telemetry/src/scrub.ts`):
in the SDK (`beforeSend`, `beforeSendLog`; request headers, cookies, query,
user, IP, breadcrumbs, tags, `debug_meta`, and extra data are dropped) and again in the
collector, which treats the SDK as untrusted. Unit, fuzz (`< 50 ms` ReDoS ceiling on 64 KiB
adversarial input), `fast-check`, and `workerd` tests seed fake emails, IPs, JWTs, tokens, and
cookies and fail if any reaches a row or captured diagnostic log. Free-text messages are best
effort. Raw `console` output still goes to Workers Logs as before; this only changes what Basin
stores.

## Retention

`basin/retention.py` runs daily (the `retention` pipeline, 03:23 UTC) and deletes errors
older than 180 days, logs older than 7, metrics older than 90 and spans older
than 14. Metrics in `basin/listed.py` go one observed UTC day at a time, once the whole day is more than
90 days old. Retention compares each listed metric's rows with its raw points, including the form
and dimensions of metrics put back on the list after verification. If they differ, retention computes
the day again. If it still doesn't match, retention keeps that day's listed points, expires everything
else and fails the run naming the day. Retention marks the day `locked` in `metrics_days` before deleting
its raw points. A locked day is never computed again. The daily tables keep five years.
The catalog's existing snapshot expiry (7 days, from the observability collector's maintenance task)
then removes the snapshots and unreferenced data files, so logs leave storage within about 14
days. `basin/test_retention.py` proves the cutoffs and checks on a disposable SQLite catalog; file
removal is Cloudflare's and is checked after deploy.
**Never put an R2 lifecycle rule on `rawkode-analytics`.**

## Live rollout runbook

Deploys and Basin infrastructure applies run on **Tartan** (`rawkode-tools-observability-collector` `default`, `maintenance`, and `infrastructure-apply`, plus `rawkode-tools-telemetry-collector / default`, `rawkode-tools-star-catcher / default`, and `rawkode-tools-telemetry-collector-monitor / monitor`). `rawkode-tools-observability-collector / infrastructure-apply` runs in the approval-gated `infrastructure` environment (`https://code.rawkode.dev/rawkode-academy/monorepo/-/x/environments`).

1. **Task `6.1` (done) — Symbols R2 bucket, Infisical folder & 19-column `telemetry_errors_pipeline`:**
   - `infrastructure/bootstrap` (`/projects/rawkode-tools/telemetry-symbols`) and `rawkode-tools-observability-collector / infrastructure-apply` (`run_01mb8jmb2d48p64m7seta5pgq2` / `att_01mb8jmb2eqr68szj6pczc69ra`) converged the private `rawkode-telemetry-symbols` R2 bucket (`r2.dev` disabled, 180-day `cloudflare_r2_bucket_lifecycle`), scoped read/write Cloudflare tokens, the 4 `SYMBOLS_*` Infisical secrets, and the 19-column `telemetry_errors_pipeline` (`rawkode-analytics` remains free of R2 lifecycle rules).
   - For future infrastructure changes, run `cuenv infrastructure plan --path projects/rawkode.tools/observability-collector` locally before merging, then approve `rawkode-tools-observability-collector / infrastructure-apply` on `https://code.rawkode.dev/rawkode-academy/monorepo/-/x/environments`.
2. **Task `1.3` (done) — 19-column `telemetry.errors` creation & `star-catcher` staging probe:**
   - Verified via Basin SQL (`run_01mb9axa1236g7gcf2j7pnsjq5` / `att_01mb9axa127tr8tr40k5g2ea84`) with all 19 columns present, zero seeded PII, and disabled stream HTTP endpoints (`run_01mb980zxthze7etyb8xj1gx3p` / `att_01mb980zy06abdezszs7mp3n4w`). The temporary staging probe was removed in PR `#499`.
3. **Task `2.2` (monitor live; Cloudflare dashboard alerts remaining) — External alerting:**
   - `"telemetry.rawkode.tools"` is listed in root `tartan.cue` `environments.monitoring.hosts`, and `tools/telemetry-collector-monitor` runs green on schedule (`*/15 * * * *`) against `GET https://telemetry.rawkode.tools/status` (`200 {"status":"ok"}`, `Cache-Control: no-store`).
   - Remaining external step: configure Cloudflare Workers Issues/Log alerts in the Cloudflare dashboard for uncaught exceptions, `503` spikes, and `401`/`429` spikes.
4. **Task `4.4` (done) — Public-key secret, WAF baseline & installed-app proof:**
   - `IP_HASH_SALT` is synced via Wrangler secrets (PR `#487`), the Free/Pro IP-only Cloudflare WAF rate-limit rule (`30 req / 10s / IP` on `/api/*` and `/v1/traces`) converged (`run_01mb90wznm5xebw28ar10jc5kq` / `att_01mb90wznn5f4j2jcpy8bh11g7`), and installed-app public-key intake is verified live with `chinstrap` (`sentry_project_id: "2"`, PR `#501`, `run_01mb9z07cgkh4sjh431k2vfbrr` / `att_01mb9z07cgn6ddf2pf2bcxc7t0`).
5. **Task `5.3` (done) — `basin-traces` handshake, real CF payload verification & `star-catcher` cutover:**
   - `CF_OTLP_TOKENS` is synced, `star-catcher` is enabled in `CF_WORKER_PROJECTS` and `basin-traces`, live `(project, trace_id)` correlation passed (`run_01mb9axa1236g7gcf2j7pnsjq5` / `att_01mb9axa127tr8tr40k5g2ea84`), and `star-catcher`'s `grafana-traces`/`grafana-logs` destinations were retired (PR `#500`).
6. **External OIDC status & OpenSpec archive (Task `8.2` resolved no-op):**
   - External OIDC traces are live (`tartan`, `86,992,099` spans in `run_01mb9z07cgkh4sjh431k2vfbrr` / `att_01mb9z07cgn6ddf2pf2bcxc7t0`). The optional `tartan-errors` staging error probe is deferred while `POST /api/1/envelope/` (with the `tartan-errors` issuer in `wrangler.jsonc`) and `scripts/verify-basin.sh` (`q9`–`q11`) remain deployed and ready.
   - PR `#289` (`describe-telemetry-reception`) closed unmerged; `multi-project-telemetry` is archived under `openspec/changes/archive/2027-01-02-multi-project-telemetry/` with its four capability specs promoted to `openspec/specs/`.

### Rollback

- **Public keys:** Set `active: false` on the offending key in `PUBLIC_PROJECTS` and redeploy (`401 revoked_key`).
- **External OIDC errors:** Remove the `tartan-errors` entry from `OTLP_ISSUERS` and redeploy.
- **Cloudflare Worker traces:** Remove `"basin-traces"` from the Worker's `observability.traces.destinations` (re-attaching `grafana-*` if needed) and/or clear `CF_WORKER_PROJECTS`.
- **Collector deploy:** Revert the collector Worker deployment safely without touching Basin streams or Iceberg snapshots.

## Tests

Run from the repository root (after `cuenv sync -A`):

```sh
(cd packages/worker-telemetry && bun run check && bun run test)
bun test tools/telemetry-collector-monitor/monitor.test.ts
(cd projects/rawkode.tools/telemetry-collector && bun run test)
(cd projects/rawkode.tools/telemetry-collector && nix develop --command sh -c 'python3 basin/test_retention.py && python3 basin/test_summarise.py')
(cd projects/rawkode.tools/observability-collector && bun test)
bun run knip --max-issues 884
```

`bun run test` inside `projects/rawkode.tools/telemetry-collector` runs `tsc --noEmit`, unit/differential/fuzz/`fast-check` tests, `tools/symbolicate/symbolicate.test.ts` (including IaC and `upload_source_maps` static contract checks), and `test/e2e.mjs` (real SDK + unmodified `star-catcher` + collector in `workerd`).
