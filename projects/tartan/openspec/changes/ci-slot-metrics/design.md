## Open decisions

Each has a suggested answer, and the rest of this change is written as if it were accepted.

| Question | Suggested | Why |
| --- | --- | --- |
| 1. How many slots get a bucket of their own? | 16 | The Namespace account has 64 vCPU and a build takes 4, so 16 is the most it can run. Changing the buckets later splits the history, so they shouldn't follow the limit. |
| 2. One release or two? | One | Both parts are small, and each release restarts Tartan. |

## Decisions

### D1 Count at the grant
Slots in use rise only when one is granted. Counting at each grant, with the new slot included, therefore sees every peak, however many builds start and end between two exports. The actor stores nothing extra.

### D2 Record after the transaction
Today the reading is taken inside the transaction. The new one is recorded once the grant is saved, so a transaction that fails or is repeated isn't counted. An attempt that renews its own slot isn't a grant and isn't counted.

### D3 Fixed buckets
The boundaries are 1, 2, 3 and so on to 16, whatever `max_concurrent` is. More than 16 slots share the last bucket, and the maximum still gives the true peak.

### D4 The limit is a reading, not a constant
An owner can change the limit while Tartan runs, so it comes from `CiControl` and not from the deployment configuration. It is recorded whenever an attempt asks for a slot and whenever the admissions are changed.

With delta metrics the SDK exports such a gauge only for an interval in which it was recorded. A quiet hour therefore has no reading of the limit, which means nothing asked, not that the limit was zero.

### D5 Delta comes from the forge
The forge exports running totals today. The OpenTelemetry Collector turns them into changes, and [removes the minimum and maximum](https://github.com/open-telemetry/opentelemetry-collector-contrib/blob/v0.167.0/processor/cumulativetodeltaprocessor/processor.go) as it does so. With the setting, the forge sends changes itself and the collector passes them on.

The forge already reads this setting, in `temporality_from_env`. `http.server.active_requests` stays a running total, because the SDK never sends an up-and-down counter as changes.

## Checked on 24 December 2026

| Claim | How |
| --- | --- |
| No production histogram from the forge has a minimum | Every point since 23 December of the seven forge histograms on the five-year list |
| Gauges are exported only when recorded, and up-and-down counters stay totals | The source of `opentelemetry_sdk` 0.28.0, the version Tartan uses |
| Only the docs mention `tartan.ci.slots.in_use` | A search of `projects/`. Nobody's private queries were checked |

Not tested: the setting on Kubernetes.

## Rollout

1. After pull request 114, which changes the same function in `CiControl`.
2. Merge, which releases and restarts Tartan once.
3. Within the hour, check in Basin that new points of `tartan.actor.call.duration` have a minimum and maximum, that `tartan.ci.slots.at_grant` arrives after the next build, and that `http.server.active_requests` still does.

Going back is safe: the points already stored stay valid, and the old release needs none of this.

## Limits

- Slots still held from before midnight count only once another is granted that day.
- Changes since the last export, 30 seconds at most, are lost when the forge dies without stopping properly.
- The history of build slots starts with this release. `tartan.ci.slots.in_use` isn't converted.
