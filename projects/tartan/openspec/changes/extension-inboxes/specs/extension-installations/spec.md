## MODIFIED Requirements

### Requirement: Upgrading runs the new package's migrations
On its first use after a configuration gave it a new version, an installation SHALL run the new package's migrations not yet applied and call `init` again, in one transaction, before anything else; a settings change alone SHALL do neither. When that fails, its data SHALL stay as it was and its calls SHALL fail; no other installation SHALL be affected.

#### Scenario: Upgrade
- **WHEN** a configuration moves an installation to a new version and one of its tools is called
- **THEN** `extension.upgraded` was recorded with the configuration, and the new migrations run before the tool

#### Scenario: Failing migration
- **WHEN** the new version's migration fails
- **THEN** the installation's calls fail, its data is unchanged, and the other extensions work

## ADDED Requirements

### Requirement: Calls use the settings in force
A call SHALL run with the version and settings of the newest configuration applied before it was made.

#### Scenario: Call after a push
- **WHEN** a configuration changed an installation's settings and one of its tools is called
- **THEN** the tool runs with the new settings
