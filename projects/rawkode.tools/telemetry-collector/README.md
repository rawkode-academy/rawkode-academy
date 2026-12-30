# Telemetry collector

Errors and logs from our Cloudflare Workers, and OpenTelemetry metrics and
traces from services that run elsewhere (Tartan and rawkode.cloud's nodes), kept in Basin (R2 Iceberg) in
the `telemetry` namespace of the analytics lake (`rawkode-analytics`). Errors are
kept 180 days, logs 7, metrics 90, spans 14. It replaces the Sentry and Grafana role for Workers. The
lake's infrastructure (streams, sinks, pipelines, tokens) lives in
`../observability-collector/infrastructure.cue`; this project is the Worker and
the jobs over the stored tables.

```
Worker + withTelemetry (@sentry/cloudflare, scrubbed)
   │  service binding TELEMETRY (props: { project })   no public URL
   ▼
telemetry-collector  ── parse Sentry envelope ── rate limit ── scrub again ── rebuild rows from an allowlist
   │ ERRORS / LOGS pipeline bindings
   ▼
stream ─► pipeline (SQL) ─► sink ─► Iceberg  telemetry.errors, telemetry.logs

service outside Cloudflare
   │  OTLP/HTTP, JSON   https://telemetry.rawkode.tools   Bearer: its own OIDC token
   ▼
telemetry-collector  ── check token ── rate limit ── scrub ── rebuild rows from an allowlist
   │ METRICS / SPANS pipeline bindings
   ▼
stream ─► pipeline (SQL) ─► sink ─► Iceberg  telemetry.metrics, telemetry.spans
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

## Sending OpenTelemetry

`POST /v1/metrics` and `/v1/traces` take OTLP/HTTP with a JSON body
(`http/json`), gzip or not, up to 4 MiB unpacked. Logs are not accepted.

There is no shared secret. The sender presents a token that its own platform
signed, with audience `https://telemetry.rawkode.tools`, and `OTLP_ISSUERS` in
`wrangler.jsonc` lists who is believed: the issuer, its public keys (a
`jwks_uri`, or `keys` for a cluster that the internet can't reach), the exact
subjects, and the `project` label their rows get. An issuer with neither is
refused. A token is taken for at most 24 hours after it was issued.

Of a resource only `service.name`, `service.instance.id`, `service.version` and
`deployment.environment.name` are kept. A sender with another way to name itself, such as
`k8s.node.name`, puts it in `service.instance.id`.

Send metrics with delta temporality. A delta point of zero is dropped, which is
most of them; cumulative points are all kept.

## What is stored

Rows are rebuilt field by field. Nothing else from the envelope is kept.

| Table | Columns |
| --- | --- |
| `errors` | event_id, project, environment, release, platform, level, handled, occurred_at, received_at, exception_type, exception_value (scrubbed), fingerprint, trace_id, method, url_path (ids templated, no host or query), frames (JSON, raw until source maps) |
| `logs` | log_id (hash, so redelivery dedupes), project, environment, release, level, logged_at, received_at, message (scrubbed), trace_id, attributes (JSON, allowlisted) |
| `metrics` | point_id (hash, so redelivery dedupes), project, service, instance, environment, release, metric, kind, unit, temporality, started_at, observed_at, received_at, value (sums and gauges), count, total, min, max, bounds and buckets (histograms, JSON arrays), attributes (JSON, sorted keys) |
| `spans` | trace_id, span_id, parent_span_id, project, service, instance, environment, release, name, kind, started_at, received_at, duration_ms, status, status_message (scrubbed), attributes (JSON), events (JSON, first 8) |

Rows are at least once: deduplicate on `event_id`, `log_id`, `point_id`, and
`trace_id` with `span_id`. Attributes go through the same scrubber as logs.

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
user, IP, breadcrumbs, tags and extra data are dropped) and again in the
collector, which treats the SDK as untrusted. The tests seed fake emails, IPs,
JWTs, tokens and cookies and fail if any reaches a row, including through a
forged envelope. Free-text messages are best effort. Raw `console` output still
goes to Workers Logs as before; this only changes what Basin stores.

## Retention

`basin/retention.py` runs daily (the `retention` pipeline) and deletes errors
older than 180 days, logs older than 7, metrics older than 90 and spans older
than 14. Metrics in `basin/listed.py` go one observed UTC day at a time, once the whole day is more than
90 days old. Retention compares each listed metric's rows with its raw points, including the form
and dimensions of metrics put back on the list after verification. If they differ, retention computes
the day again. If it still doesn't match, retention keeps that day's listed points, expires everything
else and fails the run naming the day. Retention marks the day `locked` in `metrics_days` before deleting
its raw points. A locked day is never computed again. The daily tables keep five years.
The catalog's existing snapshot expiry
(7 days, from the observability collector's maintenance task) then removes the
snapshots and unreferenced data files, so logs leave storage within about 14
days. `basin/test_retention.py` proves the cutoffs and the checks on a disposable SQLite
catalog; file removal is Cloudflare's and is checked after the first deploy.
Never put an R2 lifecycle rule on this bucket.

## Limits, on purpose

- Frames are stored as sent. Bundled Workers have no useful function names until
  source maps are resolved; grouping therefore leans on type and message.
  Source map upload and symbolication are the next milestone.
- Browser SDK and rawkode-link are next. The only public way in is OTLP with a
  token; envelopes come over the service binding alone.
- Traces from Workers are off (`tracesSampleRate: 0`).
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

Metrics and spans go the same way: merge, let the observability collector's
apply create their streams, add the `METRICS` and `SPANS` bindings, then turn on
the senders. Until the bindings exist OTLP gets 503 and nothing is lost but the
points of that time.

Rollback: revert the star-catcher commit (it never depended on the collector),
then the infrastructure.

## Tests

`bun run test` (typecheck, the collector tests, an end-to-end run of the real SDK,
the real star-catcher and the real collector in workerd) and
`python3 basin/test_retention.py` and `python3 basin/test_summarise.py`. The SDK package has its own scrub tests.
