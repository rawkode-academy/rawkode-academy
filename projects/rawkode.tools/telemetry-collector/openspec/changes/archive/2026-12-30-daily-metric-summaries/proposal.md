## Why

Metrics in `telemetry.metrics` are deleted after 90 days, so nobody can compare builds, latency or capacity with last year's. [Issue 4](https://code.rawkode.dev/rawkode-academy/monorepo/-/issues/4) settles what to keep: one summary a day, for five years, for a short named list. Weeks, months and quarters are worked out from the days when somebody asks.

**This must be live before 23 March 2027**, when the first metrics reach 90 days.

Nothing is built. Approving this also approves the suggested answers to the three [open decisions](design.md), unless the review says otherwise.

## What Changes

- **A daily table**, `telemetry.metrics_daily`: one row for each day, metric and set of dimensions.
- **A daily job** that recomputes every day that got new data since it last succeeded, and checks the result against the raw metrics.
- **New deletion rules for metrics.** Listed metrics are deleted a whole day at a time, and only after their summary has been checked again. Everything else still goes at 90 days.
- **Saved queries** for build rates, latency and server capacity.

## Capabilities

### New Capabilities
- `metric-summaries`: the list, the daily table, the job and how days are combined.
- `metric-retention`: when raw metrics and summaries are deleted.

## Not part of this

- Errors, logs and spans, product analytics and YouTube history. They keep their policies.
- Tartan's build slot metrics and its delta setting, which are a change of their own in `projects/tartan`. This job takes them when they arrive.
- CPU pressure and total object storage used. Neither has a source yet. Each is added to the list when it does.
- A page or dashboard.

## Impact

- `basin/`: the list, the job, `retention.py`, their tests and `queries.sql`.
- `env.cue`: one more scheduled pipeline. It uses the catalog token that retention uses.
- Lake: two small tables, created by the job. No new stream, sink or token.
- The Worker: none. A server's name already arrives as `service.instance.id`.
- Docs: README.
