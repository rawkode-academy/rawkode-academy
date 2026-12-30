## Open decisions

Each has a suggested answer, and the rest of this change is written as if it were accepted.

| Question | Suggested | Why |
| --- | --- | --- |
| 1. How do you hear that a day is held or a summary failed? | The scheduled run fails, after it has done everything else | It needs nothing new. If [pull request 119](https://code.rawkode.dev/rawkode-academy/monorepo/-/x/pulls.tartan.rawkode.academy/119) is approved and the job runs on Tartan, the failure also opens an issue. |
| 2. What happens to the summaries of a metric taken off the list? | They stay until they are five years old | Taking a name off the list shouldn't erase history by accident. |
| 3. Are the summaries of Tartan's rehearsal environment kept for five years too? | Yes, apart from production | They come in rarely and take few rows, and one rule for every environment is simpler. |

## The list

It is a file in `basin/`. Each entry has the metric's name, its kind, the attributes to keep as dimensions, and where needed the one service it is taken from. Attributes that aren't named are added together.

### Tartan

| Metric | Dimensions | Kind |
| --- | --- | --- |
| `tartan.ci.attempt.outcomes` | outcome | Total |
| `tartan.ci.attempt.duration` | outcome | Buckets |
| `tartan.ci.queue.duration` | none | Buckets |
| `tartan.ci.slots.at_grant` | none | Buckets |
| `tartan.ci.slots.limit` | none | Level |
| `tartan.operation.step.duration` | operation, step, outcome | Buckets |
| `tartan.actor.call.duration` | actor, action, status | Buckets |
| `tartan.actor.rpc.duration` | actor, action, status | Buckets |
| `http.server.request.duration` | route template, method, status class | Buckets |
| `http.server.active_requests` | route template, method | Level |

### Infrastructure

| Metric | Taken from | Dimensions | Kind |
| --- | --- | --- | --- |
| `process.cpu.time` | the forge | none | Total, busiest hour |
| `process.memory.usage` | the forge | none | Level |
| `http.server.response.body.size` | the forge | none | Buckets |
| `rivet_process_cpu_seconds_total` | `tartan-engine` only | none | Total, busiest hour |
| `rivet_process_resident_memory_bytes` | `tartan-engine` only | none | Level |
| `rivet_host_disk_free_bytes`, `rivet_host_disk_total_bytes` | the engine | none | Level |
| `rivet_depot_log_shard_disk_write_seconds` | the engine | phase | Buckets |
| `rivet_depot_object_store_request_duration_seconds` | the engine | operation, result | Buckets |
| `k8s.node.cpu.time` | each server | server | Total, busiest hour |
| `k8s.node.network.io` | each server | server, interface, direction | Total, busiest hour |
| `k8s.node.memory.working_set`, `k8s.node.memory.available` | each server | server | Level |
| `k8s.node.filesystem.usage`, `k8s.node.filesystem.capacity` | each server | server | Level |

`tartan-actors` reports the same CPU and memory as the forge, because it runs inside it. It is left out so that the forge isn't counted twice.

## Decisions

### D1 Three kinds of row
- **Total:** the day's sum. For infrastructure also the sum of the busiest hour, because a day's CPU hides the peak that decides when to buy hardware.
- **Buckets:** count, sum, boundaries and bucket counts. Percentiles are estimated from added-up buckets and never averaged. Points with other boundaries go in a row of their own.
- **Level:** lowest, highest, sum and number of readings. `http.server.active_requests` arrives as a running total whose value is already the level, so it is treated as one.

A metric that arrives in another form than its kind allows fails that metric's days. It is never guessed at.

### D2 Minimum and maximum may be missing
Rivet's histograms have neither, and Tartan's have none yet. A row keeps how many of its observations came with them. When days are combined, the result is marked incomplete unless all did.

### D3 The server is a dimension, other instances aren't
Every release starts a new forge instance, and production had 14 of them in its first 18 hours. Keeping them would multiply the rows for nothing. Levels of different instances are never added together: the row has the lowest and highest of any one of them. Two engine instances can share a disk, so only the lowest free space means something.

### D4 A day is the UTC day a point was observed
A point that covers midnight belongs to the day it ended. The Worker already gives a point that is more than a day old the time it arrived, so a point can't land in a day long past.

### D5 Missing isn't zero
The collector drops changes of zero. `telemetry.metrics_days` therefore records, for each day, project, service and environment, in how many of the 24 hours any metric arrived. A day with fewer than 24 is partial, and queries say so.

The same table holds each day's state (computed, verified, held or locked) and the raw points it was computed from.

### D6 Days are found by arrival, not by age
The job looks for raw rows whose `__ingest_ts`, the time they reached Basin, is after the last successful run, less six hours. It recomputes every day they touch, and always the last three complete days. After a failure the next run starts from the last success, so a late point isn't lost however long the job was broken.

### D7 Whole days, in one commit
A day is always recomputed from all its raw points, once per `point_id`. The days of one run replace the old rows in one commit. The job then reads them back, compares counts and sums with the raw points, marks the days verified, and records the run last. Sums don't depend on the order of the rows, so the same day gives the same row every time, apart from the time it was computed.

### D8 Deletion checks for itself
The job runs at 02:23 UTC and retention at 03:23, as today. They are separate pipelines, and retention doesn't trust that the job ran. Before it deletes a day it counts the raw points again.

| What it finds | What it does |
| --- | --- |
| The count matches a verified summary | Locks the summary, then deletes the day |
| The count differs | Recomputes the day and compares again |
| It still differs, or can't be computed | Holds that day, deletes everything else, and fails the run at the end |

Locking comes first. If the run dies in between, the next one finds a locked day and only deletes.

### D9 A locked day is never computed again
Its raw points are gone, so a new result would be smaller and wrong. A point that still turns up for a locked day is deleted and reported.

### D10 Weeks and months are queries
Nothing is stored for them. Totals and counts add up, buckets with the same boundaries add up, and levels keep the lowest and highest.

## Build rates

| Group | Outcomes |
| --- | --- |
| Successful work | `passed` |
| Workload failures | `failed`, `timed_out` |
| Platform failures | `infra_error`, `report_invalid` |
| Left out of rates | `cancelled`, `passed_no_work` |

- **Build failure rate** = workload failures ÷ (successful + workload failures)
- **Platform failure rate** = platform failures ÷ (successful + workload failures + platform failures)
- **Success rate** = successful ÷ (successful + workload failures + platform failures)

They count attempts, not builds. The table keeps the outcome itself, so the groups can change later.

## Measured on 24 December 2026

| | |
| --- | --- |
| Raw points | 3.8 million in production by 11:30 UTC, about 228,000 of them on the list |
| Daily rows | 325 in production by then, without the servers and the two new slot metrics |
| Rows in five years | About 600,000 for production at that rate |
| Slowest arrival | 15 seconds to the Worker, and 8 seconds from there to Basin |
| Duplicates | None yet |
| First raw point | 23 December 2026, 00:57 UTC, from Fly. Production starts at 16:53 |

A complete day will have somewhat more rows, and rows grow with the forge's routes and actors. The estimate in issue 4, under 850,000, still looks right.

## Rollout

1. The tables and the job. Fill from 23 December 2026. That day is partial.
2. Compare a week of summaries with queries on the raw metrics, written separately from the job.
3. The new `retention.py`, in a pull request of its own, after its tests pass on a disposable catalog. **Before 23 March 2027.**
4. The saved queries.

If step 3 isn't live by then, the retention pipeline has to be paused for metrics. The present one would delete the raw metrics without looking at the summaries.

Going back to the old `retention.py` is safe for the summaries but deletes held days.

## Limits

- The summaries are only as good as what arrived. An outage of the collector is a gap, shown as partial hours.
- A held day keeps its raw metrics until somebody looks at it.
- Deleted rows leave queries at once, and storage when the catalog's snapshots expire, about a week later.
- A new metric on the list gets history from the raw days that are still there, at most 90.
- The servers send nothing yet. Their rows start when Rawkode Cloud's next bundle is applied.
