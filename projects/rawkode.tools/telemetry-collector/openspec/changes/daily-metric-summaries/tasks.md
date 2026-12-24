## 1. Table and job

- [x] 1.1 The list in `basin/`, with each metric's kind, dimensions and service
- [x] 1.2 `telemetry.metrics_daily` and `telemetry.metrics_days`, partitioned by month and created by the job
- [x] 1.3 Compute a day: remove duplicates, the three kinds, hours with data
- [x] 1.4 Find the days by `__ingest_ts`, replace them in one commit, read back, verify, record the run
- [x] 1.5 Tests on a disposable catalog: late point after failed runs, same day twice, duplicates, two instances, changed boundaries, missing minimum and maximum, a gap, a wrong form, a locked day
- [x] 1.6 The scheduled pipeline at 02:23 UTC, and the new tests in the pull request pipeline
- [ ] 1.7 Fill from 23 December 2026

## 2. Compare

- [ ] 2.1 Compare a week of summaries with queries on the raw metrics that don't share code with the job
- [ ] 2.2 Check the memory and time of a run on a complete production day

## 3. Deletion, live before 23 March 2027

- [ ] 3.1 `retention.py`: unlisted metrics as now, listed ones by day with the check, lock and hold
- [ ] 3.2 Five years for both daily tables
- [ ] 3.3 Tests: a missed point, a held day beside expiring logs, a run that dies after locking, five years of made-up data with a leap day
- [ ] 3.4 Try it on a disposable copy of real days before it is merged

## 4. Queries and docs

- [ ] 4.1 Saved queries for build rates, latency and server capacity
- [ ] 4.2 Update README: the two tables, the list, retention
- [ ] 4.3 Run `bun run test`, `python3 basin/test_retention.py` and the new tests
