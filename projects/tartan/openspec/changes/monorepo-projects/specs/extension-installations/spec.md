## ADDED Requirements

### Requirement: Installations on a project
An installation SHALL belong to the repository or to one project. Each project SHALL have separate actors and databases, even for extensions installed elsewhere in that repository. Calls SHALL include `{name, root}` in the context only for project installations. A project installation SHALL receive events only from its own project's installations and the repository's Git events. Its other events and subscriptions SHALL stay in the project.

#### Scenario: Discover and call a project installation
- **WHEN** a caller lists `GET /-/api/tree/<repo path>/-/projects/<name>/extensions`
- **THEN** the response lists that project's installations
- **AND** a POST below that URL to `<id>/tools/<tool>`, `<id>/render/<slot>` or `<id>/actions/<action>` uses the same statuses as a repository call

#### Scenario: Separate issues
- **WHEN** Issues is installed on the repository and on project rawkode-chat, and an issue is created in each
- **THEN** each is issue 1 of its own installation, and neither lists the other

#### Scenario: Kanban in a project
- **WHEN** rawkode-chat installs Issues and Kanban
- **THEN** its Kanban boards show rawkode-chat's issues only

#### Scenario: Not installed on the project
- **WHEN** a tool is called on a project that doesn't install that extension
- **THEN** the API answers 404, even if the repository installs it
