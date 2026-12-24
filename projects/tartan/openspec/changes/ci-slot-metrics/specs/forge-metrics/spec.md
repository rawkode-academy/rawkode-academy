## ADDED Requirements

### Requirement: Slots in use are counted at each grant
When a CI attempt is granted a slot, and once the grant is saved, the forge SHALL record the number of slots then in use, the new one included, in the histogram `tartan.ci.slots.at_grant`, without attributes. It SHALL NOT record a renewal, a refusal or a grant that wasn't saved. The boundaries SHALL be the whole numbers from 1 to 16, whatever the limit is. The forge SHALL NOT export `tartan.ci.slots.in_use`.

#### Scenario: Peak between two exports
- **WHEN** three slots are granted one after another, and then all three are released, between two exports
- **THEN** the exported point has a count of 3 and a maximum of 3

#### Scenario: Renewal
- **WHEN** an attempt that holds a slot asks for it again with the same lease token
- **THEN** nothing is recorded in `tartan.ci.slots.at_grant`

#### Scenario: Refused
- **WHEN** an attempt asks while every slot is in use, admissions are off or another repository is next
- **THEN** nothing is recorded in `tartan.ci.slots.at_grant`

#### Scenario: The limit is raised
- **WHEN** `max_concurrent` changes from 2 to 6
- **THEN** the boundaries stay the same, and points from before and after can be added up

#### Scenario: More slots than buckets
- **WHEN** a grant brings the slots in use to 20
- **THEN** it counts in the last bucket and the maximum is 20

### Requirement: The slot limit is reported
The forge SHALL record the limit in force as the gauge `tartan.ci.slots.limit`, without attributes, whenever an attempt asks for a slot and whenever the admissions are changed.

#### Scenario: Changed by an owner
- **WHEN** an owner changes `max_concurrent` through the admissions endpoint
- **THEN** the next export carries the new limit

#### Scenario: Nothing asks
- **WHEN** no attempt asks for a slot and nobody changes the admissions for an hour
- **THEN** that hour may have no reading of the limit

### Requirement: The deployed forge exports changes
The Kubernetes deployment SHALL set `OTEL_EXPORTER_OTLP_METRICS_TEMPORALITY_PREFERENCE` to `delta`. The forge's counters and histograms SHALL then be exported as changes since the last export, and its histograms SHALL carry the minimum and maximum of that interval. Up-and-down counters SHALL stay running totals.

#### Scenario: Slowest call
- **WHEN** actor calls take 10 ms and 900 ms within one interval
- **THEN** the point stored in Basin for them has a minimum of 0.01 and a maximum of 0.9

#### Scenario: Requests in progress
- **WHEN** the forge exports `http.server.active_requests`
- **THEN** its value is the number of requests in progress, not a change
