## Purpose

Wrap a Cloudflare Worker with opt-in Sentry error and log capture through the bound Academy collector.

## ADDED Requirements

### Requirement: Make capture depend on the service binding

The wrapper SHALL leave SDK capture unconfigured without TELEMETRY. Configured envelope requests SHALL use the service binding and derive release from the version binding when present.

#### Scenario: Staged rollout

- **WHEN** a Worker has version metadata but no collector binding
- **THEN** the configuration callback returns no SDK options and no network transport is selected

### Requirement: Constrain event details

Event scrubbing SHALL strip user and request headers, omit the host, query and fragment from parsed request URLs and replace recognised identifying path segments.

#### Scenario: Request with a numeric ID

- **WHEN** an event contains a GET URL with a numeric segment, query and request headers
- **THEN** the retained request has only the method and a path with an :id placeholder

### Requirement: Bound log attributes

The default attribute filter SHALL admit at most 16 supported keys with finite numeric, boolean or scrubbed string values, skipping sensitive names and reserved SDK keys. String values SHALL be capped at 256 characters.

#### Scenario: Mixed log metadata

- **WHEN** a log includes a duration, a nested arbitrary object, a session field and an overlong description
- **THEN** the duration survives and the description is truncated
- **AND** the object and session field are absent
