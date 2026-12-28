## Purpose

Compare Academy metadata with YouTube, apply selected changes within the configured budget and support limited rollback.

## ADDED Requirements

### Requirement: Separate planning from applying

Authenticated `POST /plan` SHALL store a plan without modifying YouTube. `POST /apply` SHALL select eligible CHANGE items under the supplied filters and limit, list candidates only on dry run and otherwise enqueue them. Reports SHALL require the admin credential.

#### Scenario: Review a plan

- **WHEN** a plan contains a change, an identical item and a course-only skip
- **THEN** the dry run lists only the change and queues nothing
- **AND** an unauthenticated report request gets 401

### Requirement: Respect intervening text changes

Apply SHALL read the live snippet, preserve unmanaged properties and refuse an unexpected edit to managed text, allowing for a recognised earlier write of its own. Text rollback SHALL restore changed fields only if they still match the recorded after-values.

#### Scenario: Operator changed the title

- **WHEN** the title was changed in Studio by someone else after the reviewed plan was made
- **THEN** the consumer acknowledges a stale outcome without overwriting that title
- **AND** a new plan can surface the changed comparison

### Requirement: Handle quota and terminal failures separately

The consumer SHALL acknowledge completed, stale and missing outcomes, defer quota refusals, retry transient errors and record terminal failures or exhausted deferrals for inspection.

#### Scenario: Reserve remains

- **WHEN** the Pacific-day counter reaches 8000 and a bulk write requires more units
- **THEN** bulk work is deferred while a small priority update can still fit
- **AND** a deferral beyond the eighth is recorded instead of being re-enqueued
