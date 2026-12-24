## Why

Metrics are deleted after 90 days, and [issue 4](https://code.rawkode.dev/rawkode-academy/monorepo/-/issues/4) keeps daily summaries of a few of them for five years. Two things in Tartan have to change first, because what isn't recorded now can't be filled in later:

- **Build slots.** `tartan.ci.slots.in_use` is read before a slot is granted, and only the last reading in each 30 seconds is kept. It can't show how close we came to the limit.
- **Slowest and fastest.** No production histogram has had a minimum or maximum since Tartan moved to Kubernetes. Fly had a setting that kept them, and Kubernetes doesn't have it.

Nothing is built. Approving this also approves the suggested answers to the two [open decisions](design.md), unless the review says otherwise.

## What Changes

- **`tartan.ci.slots.at_grant`**: a histogram of the slots in use, counted at each grant with the new one included.
- **`tartan.ci.slots.limit`**: the limit at that time, so that use can be compared with it.
- **`tartan.ci.slots.in_use` goes away.** Only the docs mention it.
- **Delta metrics**: `OTEL_EXPORTER_OTLP_METRICS_TEMPORALITY_PREFERENCE=delta` in `gitops/kustomization.yaml`. The forge's own histograms get their minimum and maximum back.

## Capabilities

### New Capabilities
- `forge-metrics`: what the forge measures about build slots, and how it exports its metrics.

## Not part of this

- The daily summaries and the deletion rules. They are a change of their own in the telemetry collector.
- The Rivet engine's metrics. They are scraped, so they still have no minimum or maximum.
- `tartan.jetstream.lag`, which stays off the five-year list.

## Impact

- Forge: `CiControl` and the instruments in `tartan-telemetry`. No new table, API or setting of ours.
- Deployment: one line. Merging restarts Tartan once.
- Telemetry collector: none. It takes both forms already.
- Docs: Observability.
