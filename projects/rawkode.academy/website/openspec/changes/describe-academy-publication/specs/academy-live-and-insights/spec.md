## Purpose

Report confirmed Studio playback and collect bounded audience events for scheduled aggregate reporting.

## ADDED Requirements

### Requirement: Return a safe empty live state

An absent slug, missing binding, failed lookup, invalid playback data or response at or beyond the two-second deadline SHALL result in live false with null playback and session.

#### Scenario: Late confirmation

- **WHEN** Studio eventually returns a valid playback URL but misses the deadline
- **THEN** the caller gets the empty state without caching a failure

### Requirement: Retire the previous live trigger

The legacy webhook SHALL reject a body over 64 KiB with 413 and malformed JSON with 400. A valid stream-started event object SHALL be marked ignored with 202.

#### Scenario: Legacy event arrives again

- **WHEN** a client posts the same valid live event twice
- **THEN** both responses indicate legacy handling and no notification is dispatched

### Requirement: Validate event batches

A mismatched supplied Origin SHALL yield 403. After this check do-not-track value 1 SHALL skip ingestion. Other requests MUST contain 1–50 events within a 64 KiB body. Missing or failing RPC SHALL yield 503.

#### Scenario: No declared length

- **WHEN** the body stream exceeds 64 KiB with no content length
- **THEN** reading stops with 413 before the collector is called

### Requirement: Separate scheduled work

The daily analytics cron SHALL schedule a snapshot refresh and return before content comparison. The hourly job SHALL still schedule comparison with KV present even if the snapshot already exists.

#### Scenario: Hourly repair

- **WHEN** the current snapshot key is absent and dependencies are configured
- **THEN** a refresh can run alongside change detection without a page request
