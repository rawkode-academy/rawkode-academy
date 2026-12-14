# Private Worker error pilot

Local only. No deployment task, active resources, public ingress or production
producer changes. The existing observability collector archives every accepted
CloudEvent in rawkode-analytics. Its analytics binding and web exceptions stay
separate. Never route error envelopes there.

## Reproduce

From the repository root with Node 24, Bun and cuenv 0.89.0:

```sh
cuenv sync -A
bun install --filter academy-error-collector --frozen-lockfile
cd projects/rawkode.tools/error-collector
bun run test
WRANGLER_SEND_METRICS=false bun x wrangler deploy --dry-run --outdir /tmp/error-build
python -m venv /tmp/error-iceberg
/tmp/error-iceberg/bin/python -m pip install 'pyiceberg[sql-sqlite,pyarrow]==0.12.0'
/tmp/error-iceberg/bin/python basin/retention.py
```

The cuenv test task runs the same Bun script in the inherited Nix shell.
Miniflare runs both bundled handlers with local outbound interception. A
throwing URL getter exercises the redirect handler. Invalid fixture JSON
exercises the scheduled GitHub response parser. The sink test double records
batches after the emulator's no-op Pipeline binding accepts them. No global
fetch patch, DNS destination, DSN, retry queue or fallback transport is needed.

## Deployment contract (blocked)

| Pilot, owner | Opt-in wrapper | Service binding entrypoint | ID | Collector release pin |
| --- | --- | --- | --- | --- |
| rawkode.link, @rawkode | pilots/link.ts | Links | 1 | LINK_RELEASE |
| star-catcher, @rawkode | pilots/stars.ts | Stars | 2 | STARS_RELEASE |

When approved, build each wrapper as that producer's main with its existing
bindings intact. Add only its named Service Binding, e.g.
`{"binding":"ERRORS","service":"rawkode-tools-error-collector","entrypoint":"Links"}`.
Set ERROR_RELEASE to the deployed producer's full lowercase Git SHA and pin it
on the collector. Clear the corresponding collector pin to disable one project.
Use ENVIRONMENT=test or production. Reject mismatches during rollout. Never bind
other producers to these entrypoints. Dern, client apps and CLI ingress are
excluded. Keep any future Dern policy separately reviewed and default denied.

The shared helper creates a Sentry SDK error envelope directly from an
allowlisted exception class and one static handler frame. Grouping is coarse
by design. No exception text, dynamic stack, ambient context, PII, traces or
sessions. Use capture for handled errors only. The wrapper rethrows the original
exception and schedules delivery with waitUntil. Existing host logging of
uncaught errors remains a separate review gate. The collector accepts one
identity-encoded error within five minutes, up to 64 KiB and 15 skipped items.
It logs only project, status and dropped count. A 202 means Pipeline acceptance.
Delivery is best effort. There is no durable retry or cross-request backoff.

1. Review the isolated #ErrorLake definition before wiring it into a separate
   cuenv state module. Do not activate automatic apply. The existing collector's
   infrastructure.cue documents rejection of bucket-scoped sink tokens. **Block
   deployment until the sink accepts least privilege.** Have the provisioning
   identity obtain a short-lived secret via Infisical OIDC for this project only.
   Restrict Catalog Write and required object read/write to rawkode-errors.
   Verify denial on other buckets, provider write-only handling and absence of
   token values from plans, state, logs and outputs. If unsupported, stop. Do
   not copy the account-wide workaround. Separate maintenance write credentials
   from read-only analyst Catalog/SQL access. Workers receive no storage keys.
2. Review basin/001.sql as the first immutable migration. Confirm only the new
   bucket, catalog, errors namespace, errors.events_v1 sink, stream and pipeline
   are involved. Verify Parquet types and both UTC timestamp casts on disposable
   data. Use a new version for schema changes. Reject any analytics replacement.
3. Verify the stream reports worker_binding enabled and HTTP disabled. Bind
   `pipelines: [{"binding":"ERRORS","stream":"<verified stream ID>"}]`
   and a dedicated `ratelimits` binding named QUOTA with an unused namespace
   and simple limit 60 per 60 seconds per project per location. This is an
   approximate local limit. Missing bindings fail closed. Check the collector
   has zero routes and domains and both workers.dev and preview URLs disabled
   after upload and before binding either pilot. No public workaround.
4. Before rollout, repeat both synthetic tests with unique markers in a private
   staging environment. Check egress, logs and rows for leaks. Match release,
   project and event ID, record time from 202 to first SQL result, exercise
   throttling and outages. Run basin/queries.sql individually. Schedule its
   last query every five minutes and page the owner after two breaches. Also
   alert on sustained 503s, missing canary rows beyond two sink rolls, rising
   429s, duplicate rate and purge age. No alert delivery is active here.

## Retention gate

**Never apply R2 lifecycle expiry to Iceberg data, manifests or metadata.**
The local test uses mixed-age rows and a temporary SQLite catalog. It proves
logical deletion, retained historical access, snapshot expiry, loss of snapshot
references and continued writes. Old files still exist. Neither physical cleanup
nor live Basin retention has been verified. No purge is scheduled.

1. On a disposable Catalog table use a separate PyIceberg REST writer. Append
   markers at cutoff minus one second, cutoff and now. Capture snapshot IDs
   and file paths. Compute cutoff once in UTC from receipt time and the
   configured retentionDays (30 by default). Run the test's LessThan delete,
   reload and verify the two survivors through both writer and Basin SQL.
   Record when the old marker disappears. Confirm a pre-delete snapshot can
   still read it. Repeat with concurrent appends and retry conflicts on fresh
   metadata. Basin SQL is read-only.
2. After a recovery window (start with seven days), expire eligible snapshots
   using Catalog maintenance. Inspect all remaining snapshots, tags and
   branches. Verify old paths are unreferenced. Stop if any remain pinned.
   Use an Iceberg-aware orphan scan in dry-run mode with a grace period longer
   than every writer, retry and compaction window (at least seven days).
   Recheck references before cleanup with writers quiesced. Verify physical
   absence, recovery-copy policy and another append/read. Record actual times.
   Stop if Catalog cannot support safe orphan cleanup.
3. Only after proof, schedule daily deletion, monitor last success and oldest
   receipt, and page if a run is missed or rows exceed retention plus one day.
   Track physical cleanup separately from query visibility.
