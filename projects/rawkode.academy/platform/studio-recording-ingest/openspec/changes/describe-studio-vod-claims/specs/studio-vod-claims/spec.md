## Purpose

Turn an R2 ready marker into one attributable canonical video output and an idempotent transcode request.

## ADDED Requirements

### Requirement: Check source identity before claiming

The consumer SHALL compare the current marker with the notification ETag and verify the referenced source object, bucket and normalized ETag before claiming the output.

#### Scenario: Overwritten marker

- **WHEN** the current ready marker has a different ETag from the creation event
- **THEN** the event is rejected without dispatch or a canonical status write

### Requirement: Keep active deliveries recoverable

An in-flight duplicate SHALL retry after its processing lease. A new owner SHALL be able to reclaim an expired event while prior owners cannot advance it. Triggered and rejected duplicates SHALL be acknowledged.

#### Scenario: Worker lost before dispatch

- **WHEN** a duplicate arrives during the first owner's active lease and the owner then exits
- **THEN** the message is delayed and a subsequent delivery can reclaim the expired lease
- **AND** the stale owner's next guarded transition cannot complete the new delivery

### Requirement: Respect the first attributable output

A different recording identity or an unattributed existing canonical stream SHALL block dispatch. Matching completed status plus a stream SHALL allow the claim to be recorded without starting a new transcode.

#### Scenario: Stream already present

- **WHEN** a ready marker names a video with an existing master playlist but no status
- **THEN** the event is rejected as a canonical output conflict and the stream remains untouched

### Requirement: Reuse dispatch identity

The consumer SHALL write queued status only in the absence of existing status, reuse a saved job reference and otherwise submit the same job ID on an exact retry.

#### Scenario: Ambiguous RPC result

- **WHEN** processing accepted the job but ingest lost its response before saving a reference
- **THEN** redelivery asks for the same transcode ID and preserves any intervening running status
- **AND** the returned reference can be persisted before marking the event triggered
