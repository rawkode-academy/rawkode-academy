## ADDED Requirements

### Requirement: A push to main applies each project's configuration
After a push to `main` has updated the project graph, the forge SHALL apply each project's configuration to that project as it applies a repository's configuration: it SHALL check it, initialise required extensions first, and record `extension.*` events and then `config.applied`, each carrying the project's name. A project's configuration that is refused SHALL record `config.refused` for that project only. Other projects and the repository's own configuration SHALL still be applied.

#### Scenario: Installing on a project by push
- **WHEN** a push adds Issues to the root's `projects` defaults
- **THEN** each project gains an Issues installation, and the log records `extension.installed` for each with its project

#### Scenario: One project refused
- **WHEN** one project's configuration names an unpublished version
- **THEN** `config.refused` is recorded for that project, and every other project is applied
