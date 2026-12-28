## Purpose

Materialise consistent build inputs, Cloudflare Worker modes and Cuenv tasks from per-service CUE declarations.

## ADDED Requirements

### Requirement: Respect managed and scaffold files

The generator SHALL emit the read-model entrypoint and schema publisher in managed mode when the read model is enabled, and the write-model and HTTP entrypoints in scaffold mode when those modes are enabled.

#### Scenario: HTTP-only content

- **WHEN** content selects HTTP with data, read and write disabled
- **THEN** the resulting service has the rpc Worker with the bucket binding and no generated read publisher or migration command

### Requirement: Generate the migration boundary

The generator SHALL include a migration command only for a data model with a D1 binding named DB and a read or HTTP Worker. Workflow exports SHALL be confined to the write Worker.

#### Scenario: Read and write service

- **WHEN** a service declares a data model, DB, both workers and a workflow
- **THEN** migration appears before deployment and the write configuration owns the workflow
- **AND** the read configuration contains no workflow export
