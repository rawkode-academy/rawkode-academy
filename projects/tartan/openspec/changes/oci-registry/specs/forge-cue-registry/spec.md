## MODIFIED Requirements

### Requirement: The forge serves a read-only OCI registry
The gateway SHALL serve the OCI Distribution read API at `/v2/` for modules — manifests, blobs and tag lists, `GET` and `HEAD` — from the object store, so `CUE_REGISTRY=<forge>` resolves modules with the `cue` command, with no credential. Writes to a module's name SHALL be refused. A module's name is one whose first element has a dot, or one the deployment lists. `GET /v2/` SHALL answer 401 with a Basic challenge when no credential is sent (see forge-oci-registry).

#### Scenario: cue fetches a module
- **WHEN** a person runs `cue mod tidy` with `CUE_REGISTRY` set to the forge and imports a module the forge serves
- **THEN** the module is fetched from the forge

#### Scenario: Push refused
- **WHEN** a client starts a blob upload at `/v2/<module name>/blobs/uploads/`
- **THEN** the forge answers 405
