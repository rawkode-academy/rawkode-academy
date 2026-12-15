# Telemetry collector

Errors and logs from our Cloudflare Workers, kept in Basin (R2 Iceberg) in the
`telemetry` namespace of the analytics lake (`rawkode-analytics`). Errors are
kept 180 days, logs 7. It replaces the Sentry and Grafana role for Workers. The
lake's infrastructure (streams, sinks, pipelines, tokens) lives in
`../observability-collector/infrastructure.cue`; this project is the Worker and
the retention job.

```
Worker + withTelemetry (@sentry/cloudflare, scrubbed)
   │  service binding TELEMETRY (props: { project })   no public URL
   ▼
telemetry-collector  ── parse Sentry envelope ── rate limit ── scrub again ── rebuild rows from an allowlist
   │ ERRORS / LOGS pipeline bindings
   ▼
stream ─► pipeline (SQL) ─► sink ─► Iceberg  telemetry.errors, telemetry.logs
```

## Wiring a Worker

1. `"@rawkodeacademy/worker-telemetry": "workspace:*"` in its `package.json`.
2. Wrap the default export: `export default withTelemetry<Env, ExportedHandler<Env>>({ fetch, scheduled })`,
   with `Env extends TelemetryEnv`.
3. In `wrangler.jsonc`:

```jsonc
"version_metadata": { "binding": "CF_VERSION_METADATA" },
"services": [{
  "binding": "TELEMETRY",
  "service": "rawkode-tools-telemetry-collector",
  "entrypoint": "Ingest",
  "props": { "project": "star-catcher" }
}]
```

The release is Cloudflare's version ID, so nothing is pinned or kept in step.
Without the binding the SDK stays off. `props.project` is the label on every
row; any Worker in the account could claim any name, which is accepted.

## What is stored

Rows are rebuilt field by field. Nothing else from the envelope is kept.

| Table | Columns |
| --- | --- |
| `errors` | event_id, project, environment, release, platform, level, handled, occurred_at, received_at, exception_type, exception_value (scrubbed), fingerprint, trace_id, method, url_path (ids templated, no host or query), frames (JSON, raw until source maps) |
| `logs` | log_id (hash, so redelivery dedupes), project, environment, release, level, logged_at, received_at, message (scrubbed), trace_id, attributes (JSON, allowlisted) |

Rows are at least once: deduplicate on `event_id` and `log_id`.

## PII

Scrubbed twice with the same rules (`packages/worker-telemetry/src/scrub.ts`):
in the SDK (`beforeSend`, `beforeSendLog`; request headers, cookies, query,
user, IP, breadcrumbs, tags and extra data are dropped) and again in the
collector, which treats the SDK as untrusted. The tests seed fake emails, IPs,
JWTs, tokens and cookies and fail if any reaches a row, including through a
forged envelope. Free-text messages are best effort. Raw `console` output still
goes to Workers Logs as before; this only changes what Basin stores.

## Retention

`basin/retention.py` runs daily (the `retention` pipeline) and deletes errors
older than 180 days and logs older than 7. The catalog's existing snapshot expiry
(7 days, from the observability collector's maintenance task) then removes the
snapshots and unreferenced data files, so logs leave storage within about 14
days. `basin/test_retention.py` proves the cutoffs on a disposable SQLite
catalog; file removal is Cloudflare's and is checked after the first deploy.
Never put an R2 lifecycle rule on this bucket.

## Limits, on purpose

- Frames are stored as sent. Bundled Workers have no useful function names until
  source maps are resolved; grouping therefore leans on type and message.
  Source map upload and symbolication are the next milestone.
- Browser SDK and rawkode-link are next; the collector has no public ingress.
- Traces are off (`tracesSampleRate: 0`).
- Rows from tests carry `environment` `staging`; filter on it. There is one set of tables.
- No alerting yet. `basin/queries.sql` has the spike query the alerter will run.

## Rollout

1. Apply the Infisical folder (infrastructure/bootstrap), then merge. The
   observability collector's apply adds two streams, sinks and pipelines and the
   token copy; the collector deploys with no pipeline bindings (it answers 503).
2. Add the `ERRORS` and `LOGS` pipeline bindings (stream IDs from the apply) to
   `wrangler.jsonc`; merge.
3. star-catcher deploys with its TELEMETRY binding (the collector must exist).
4. Verify: force a log line, wait for the sink roll (up to 5 minutes), query
   `telemetry.logs` and `telemetry.errors`, check no seeded data, and that the
   streams' HTTP endpoints are disabled.

Rollback: revert the star-catcher commit (it never depended on the collector),
then the infrastructure.

## Tests

`bun run test` (typecheck, 9 collector tests, an end-to-end run of the real SDK,
the real star-catcher and the real collector in workerd) and
`python3 basin/test_retention.py`. The SDK package has its own scrub tests.
