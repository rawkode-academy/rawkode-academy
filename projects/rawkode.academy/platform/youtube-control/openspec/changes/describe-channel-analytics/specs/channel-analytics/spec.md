## Purpose

Collect read-only channel and per-video observations into the analytics lake and detect missing history.

## ADDED Requirements

### Requirement: Collect mapped videos

Daily collection SHALL use distinct valid YouTube mappings including course videos, tolerate missing titles and batch sorted IDs in groups of at most 200. An empty usable mapping result SHALL fail the step.

#### Scenario: Course videos without titles

- **WHEN** 201 eligible IDs are returned and the title lookup fails
- **THEN** catalogue entries still have external IDs and blank titles
- **AND** each per-video report is queried in two batches, one of 200 IDs and one of 1

### Requirement: Detect undercounts in one direction

Reconciliation SHALL compare latest-per-day lake totals with public counters from requests of up to 50 IDs. It SHALL flag a stored total strictly below (95 percent of the public count) minus 25, treating absent lake totals as zero and skipping missing public counts.

#### Scenario: Boundary for one thousand views

- **WHEN** three mapped videos each have 1000 public views and lake totals of 924, 925 and 1100
- **THEN** only the first is flagged
- **AND** a fourth with no public counter is excluded from drift

### Requirement: Expose and repair gaps

A drift result SHALL start a date-keyed videos backfill scoped to drifting IDs and mark repeats from yesterday as persistent. A reconciliation error SHALL remain visible independently of collection success.

#### Scenario: Persistent gap

- **WHEN** a previously drifting ID still falls below tolerance today
- **THEN** the ID is eligible for today's heal and the persistent count increases

#### Scenario: No SQL credential

- **WHEN** the reporting steps succeed but the reconciliation credential is missing
- **THEN** the sync returns its summary with a reconciliation error and no heal
