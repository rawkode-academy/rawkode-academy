# metric-retention Specification

## Purpose

What expires when, and the check a day of listed metrics passes before its raw points are deleted.

## Requirements

### Requirement: Metrics that aren't listed expire at 90 days
Retention SHALL delete raw metrics that aren't on the list, or come from another service than the list names, 90 days after they were received, as before, whatever the state of any summary. It SHALL keep the cutoffs of errors, logs and spans.

#### Scenario: Unlisted metric
- **WHEN** a raw point of an unlisted metric is 91 days old
- **THEN** it is deleted, although a day of listed metrics is held

### Requirement: Listed metrics are deleted by whole days, after a check
Retention SHALL delete a listed metric's raw points one observed UTC day at a time, once the whole day is more than 90 days old. Just before that it SHALL count the day's raw points again and compare them with the summary. If they differ it SHALL recompute the day and compare once more. It SHALL lock the summary before it deletes the raw points.

#### Scenario: Point that every run missed
- **WHEN** the raw points of an old day are one more than its summary counted
- **THEN** the day is recomputed with that point, locked and then deleted

#### Scenario: Day not old enough
- **WHEN** a day ended 89 days and 23 hours ago
- **THEN** none of its listed raw points are deleted

#### Scenario: Run dies after locking
- **WHEN** retention stops after locking a day and before deleting its raw points
- **THEN** the next run deletes them and leaves the summary as it is

#### Scenario: Point for a locked day
- **WHEN** a raw point turns up for a day that is locked
- **THEN** it is deleted and reported, and the summary doesn't change

### Requirement: A day that doesn't match is held
A day whose summary is missing or still differs after recomputing SHALL be held: its listed raw points SHALL stay, and the run SHALL fail and name the day, after it has finished everything else. A held day SHALL NOT stop other days, unlisted metrics, errors, logs or spans from expiring.

#### Scenario: Summary can't be computed
- **WHEN** one old day's summary can't be computed
- **THEN** its listed raw points stay, logs older than 7 days are deleted, and the run fails naming that day

#### Scenario: Held day is repaired
- **WHEN** the cause is fixed and the next run's count matches
- **THEN** the day is locked and its raw points are deleted

### Requirement: Summaries are kept for five years
Retention SHALL delete the rows of a day, in both daily tables, on the first run whose UTC date is later than the same date five years on. For 29 February that date SHALL be 28 February. Taking a metric off the list SHALL NOT delete its summaries earlier.

#### Scenario: Five years later
- **WHEN** retention runs on 23 December 2031
- **THEN** the rows of 22 December 2026 are gone and those of 24 December 2026 are kept

#### Scenario: Leap day
- **WHEN** retention runs on 28 February 2033
- **THEN** the rows of 29 February 2028 are kept, and they are gone after the run on 1 March 2033

#### Scenario: Taken off the list
- **WHEN** a metric is taken off the list
- **THEN** its daily rows stay until they are five years old, and its raw points expire at 90 days
