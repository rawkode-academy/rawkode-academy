## REMOVED Requirements

### Requirement: Required extensions are initialised first
**Reason**: applying a configuration no longer starts extensions.
**Migration**: none; an installation is initialised on its first use.

## ADDED Requirements

### Requirement: A configuration is stored at once
After the checks pass, the forge SHALL store the configuration of the repository and of all its projects in one transaction, without calling any installation. The work of the repository actor SHALL NOT grow with a call for each project.

#### Scenario: Many projects
- **WHEN** a push changes the settings of an extension installed on 100 projects
- **THEN** the change is stored in one transaction, no extension is started for it, and every later call gets the new settings

#### Scenario: Failure while storing
- **WHEN** storing the configuration fails
- **THEN** no installation changes, and the configuration is applied again later

### Requirement: Installations are told of new settings on request
When a configuration changes the version or settings of installations that registered for `settings.changed`, the repository SHALL record that event naming them, and only they SHALL receive it.

#### Scenario: A mirror is added
- **WHEN** a push adds a mirror to the settings of Mirrors
- **THEN** Mirrors receives `settings.changed` and pushes to it without waiting for its timer
