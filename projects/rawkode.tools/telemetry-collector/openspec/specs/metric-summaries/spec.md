# metric-summaries Specification

## Purpose

One verified row a day for each listed metric, kept after its raw points expire.

## Requirements

### Requirement: Listed metrics have a daily summary
The daily job SHALL keep, in `telemetry.metrics_daily`, one row for each UTC day, project, service, environment, listed metric, unit, set of kept dimensions and, for buckets, set of boundaries. The list SHALL name each metric's kind and dimensions. Attributes that aren't named SHALL be combined. A point SHALL belong to the day it was observed, and one that covers midnight to the day it ended. Every row SHALL say how many raw points it was computed from, and when.

#### Scenario: Dimension that isn't kept
- **WHEN** requests to one route arrive from browsers and from Git
- **THEN** they are in one row, because the kind of client isn't on the list

#### Scenario: Rehearsal
- **WHEN** the rehearsal environment sends the same metric as production
- **THEN** each has rows of its own

#### Scenario: Metric not on the list
- **WHEN** a metric that isn't listed arrives
- **THEN** it has no daily row

#### Scenario: Across midnight
- **WHEN** a point covers 23:59:45 to 00:00:15
- **THEN** it belongs to the second day

### Requirement: Rows keep what their kind needs
A total SHALL keep the day's sum, and for infrastructure the sum of the busiest hour. Buckets SHALL keep the count, the sum, the boundaries, the bucket counts, the minimum and maximum if any, and how many observations came with them. A level SHALL keep the lowest and highest reading, their sum and their number, and SHALL NOT add readings of different instances into one level. A metric that arrives in a form its kind doesn't allow SHALL fail its day and SHALL NOT be summarised.

#### Scenario: Two instances
- **WHEN** two engine instances report 400 GB and 380 GB of free space
- **THEN** the lowest is 380 GB and the highest is 400 GB

#### Scenario: Boundaries changed
- **WHEN** a release changes a histogram's boundaries in the middle of a day
- **THEN** that day has two rows for it, and their buckets are never added up

#### Scenario: Minimum and maximum partly missing
- **WHEN** 60 of 100 observations came with a minimum and maximum
- **THEN** the row keeps both values and the number 60, and a query over that day marks them incomplete

#### Scenario: Wrong form
- **WHEN** a metric listed as a total arrives as a gauge
- **THEN** that metric's day fails and keeps the rows it had, the run fails at the end, and the other metrics are summarised

### Requirement: Gaps are shown
The job SHALL record, for each day, project, service and environment, in how many of the 24 hours any metric arrived. A day with fewer than 24 SHALL be shown as partial. An absent row SHALL NOT be read as zero. Computing a day again SHALL NOT lower its hours, because unlisted metrics expire first.

#### Scenario: Exporter down for three hours
- **WHEN** a service sends nothing between 04:00 and 07:00
- **THEN** its day has 21 hours and is partial

#### Scenario: First day
- **WHEN** the table is filled from 23 December 2026
- **THEN** that day is partial

### Requirement: Late points reach their day
Each run SHALL recompute every day touched by raw rows that reached Basin since the last successful run, with an overlap, and always the last three complete days that aren't locked. A run SHALL count as successful only after its days are written, read back and equal to the raw points.

#### Scenario: Late point while the job is broken
- **WHEN** the job succeeds on 24 December, a point for 23 December arrives after that, and the job fails on 25 and 26 December
- **THEN** the run on 27 December recomputes 23 December with that point

#### Scenario: Read back differs
- **WHEN** the rows read back don't match the raw points
- **THEN** the day isn't verified, the run fails, and the next run starts from the last success

### Requirement: Recomputing is repeatable
The job SHALL compute a day from all its raw points, counting each `point_id` once, and SHALL replace the day's rows of listed metrics in one commit. Computing the same raw points again SHALL give the same rows apart from the time of computation. A locked day SHALL NOT be computed again. Neither SHALL a day in which a listed metric has fewer raw points than its summary was computed from: the run SHALL fail and name both.

#### Scenario: Same day twice
- **WHEN** a day is computed twice with no new points
- **THEN** its rows are the same apart from the time of computation, and there are no more of them

#### Scenario: Redelivered point
- **WHEN** a point is stored twice with one `point_id`
- **THEN** it counts once

#### Scenario: Metric taken off the list
- **WHEN** a day is computed again after one of its metrics was taken off the list
- **THEN** that metric's rows stay as they were

#### Scenario: Raw points went missing
- **WHEN** a listed metric has 9 raw points on a day whose summary was computed from 10
- **THEN** the day's rows stay as they were, and the run fails naming the day and the metric

#### Scenario: Job dies while writing
- **WHEN** the job stops before its commit
- **THEN** readers still see the old rows of every day

#### Scenario: Locked day
- **WHEN** a day's raw points have been deleted and the job is told to compute it
- **THEN** it refuses, and the rows stay as they were

### Requirement: Saved queries answer over any period
`basin/queries.sql` SHALL have queries for build rates, latency percentiles and server capacity over days, weeks, months and quarters, computed from the daily rows. Percentiles SHALL come from added-up buckets. A rate with nothing counted SHALL be "no data" and not zero. Results that include a partial day SHALL say so.

#### Scenario: A week against the raw metrics
- **WHEN** a week's attempts are counted from the daily rows and from the raw points
- **THEN** both counts are the same

#### Scenario: Platform trouble
- **WHEN** a month has 90 `passed`, 6 `failed`, 4 `timed_out`, 5 `infra_error` and 20 `cancelled` attempts
- **THEN** the build failure rate is 10 of 100, the platform failure rate 5 of 105 and the success rate 90 of 105

#### Scenario: Only cancelled builds
- **WHEN** every attempt of a week was cancelled
- **THEN** its rates are "no data"
