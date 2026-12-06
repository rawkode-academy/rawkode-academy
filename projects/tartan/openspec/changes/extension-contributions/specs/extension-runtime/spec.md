# Spec Delta

## MODIFIED Requirements

### Requirement: Components of the tartan:ext world run unchanged
The host SHALL run any component of the `tartan:ext@0.2.0` world. Interfaces added within a world version SHALL be additive, so components built for it keep running; a new world version MAY change exports, and packages SHALL then target it. A component that does not fit the world SHALL be refused.

#### Scenario: Issues runs as built
- **WHEN** the Issues component is called to create, list and render issues
- **THEN** each call succeeds and its renders are `tartan-ui@2` documents

#### Scenario: Not a component
- **WHEN** bytes that are not a component are compiled
- **THEN** they are refused

### Requirement: SQL reaches only the installation's own tables
An extension's SQL SHALL run against its installation's own database; statements touching the host's `_tartan_*` tables, `ATTACH`, `DETACH`, `PRAGMA` or `VACUUM` SHALL be refused with `denied`. During `render`, `badges` and `provide-context`, only a single `SELECT` or `WITH` query SHALL be allowed and effects SHALL be refused. This guard prevents mistakes; it is not a sandbox.

#### Scenario: Host table
- **WHEN** an extension queries `_tartan_kv`
- **THEN** the call gets `denied`

#### Scenario: Writing while rendering
- **WHEN** a render runs an `INSERT`
- **THEN** the statement is refused and nothing is written

### Requirement: Calls carry the caller's principal
A `tool`, `render`, `badges` or `act` call SHALL give the extension the request's principal as `viewer`: `{kind: user, id: <account>}` for a person, or `{kind: agent, id: "token:<id>", on-behalf-of: <account>}` for a token. `render`, `badges` and `act` calls SHALL also carry the principal's rights in `rights`, and `render` and `act` calls from a view the catalogue slot in `slot` and the page or slot entry in `contribution`.

#### Scenario: Person renders a view
- **WHEN** a signed-in person opens the Issues page
- **THEN** the render's viewer is `{kind: user, id: <their account>}`, its slot `repo.tab`, its contribution `issues` and its rights theirs

#### Scenario: Agent calls a tool
- **WHEN** an owner's token calls an Issues tool
- **THEN** the call's viewer is an agent on behalf of the owner's account
