# Spec Delta

## MODIFIED Requirements

### Requirement: Calls are permitted by the manifest
A call SHALL succeed only if the caller's manifest `permissions.calls` names the target extension and tool; otherwise it SHALL be refused with `denied`. Calls SHALL be refused during `provide-context`. During `render` and `badges` a call SHALL reach only a tool the target's manifest declares `access: "read"`, run read-only; any other SHALL be refused with `denied`.

#### Scenario: Missing permission
- **WHEN** a Kanban without `permissions.calls` moves a card
- **THEN** the call is refused with `denied` (the API answers 403) and the issue is unchanged

#### Scenario: Reading another extension while rendering
- **WHEN** Kanban renders a board whose columns are an Issues property, calling Issues' `properties`
- **THEN** the call succeeds read-only and the board is rendered
