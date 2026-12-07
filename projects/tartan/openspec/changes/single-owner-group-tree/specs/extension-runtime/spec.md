## MODIFIED Requirements

### Requirement: Effects apply only after success
Events an extension emits and timers it sets SHALL be applied only when the call returns `Ok`. Emitted events SHALL appear as `x.<extension-id>.<type>` in the installation's log, with the installation, the repository's parent group (`parent_id`), the repository and its path. `notify` and why-note contributions SHALL answer `unavailable` until they are implemented.

#### Scenario: Emitted event
- **WHEN** a successful call emits `seen`
- **THEN** the installation's log gains `x.<extension-id>.seen`

#### Scenario: Nested repository
- **WHEN** an installation on `acme/platform/api` emits `seen`
- **THEN** the event carries the path `acme/platform/api` and the id of the group `acme/platform` as `parent_id`
