## ADDED Requirements

### Requirement: Installations on a project
An installation SHALL belong to the repository or to one of its projects. A project's installations SHALL have their own actors and databases, separate from the repository's installations of the same extension and from other projects'. They SHALL be called at `POST /-/api/orgs/<org>/repos/<repo>/projects/<name>/extensions/<id>/tools/<tool>`, and `…/render/<slot>` and `…/actions/<action>`, with the same statuses as repository installations, and listed at `GET …/projects/<name>/extensions`. A call SHALL carry the project `{name, root}` in its context. A repository installation's context SHALL carry no project. A project installation's events and subscriptions SHALL stay within that project: it SHALL receive only events from its own project's installations, and from the repository's own Git events.

#### Scenario: Separate issues
- **WHEN** Issues is installed on the repository and on project rawkode-chat, and an issue is created in each
- **THEN** each is issue 1 of its own installation, and neither lists the other

#### Scenario: Kanban in a project
- **WHEN** rawkode-chat installs Issues and Kanban
- **THEN** its Kanban boards show rawkode-chat's issues only

#### Scenario: Not installed on the project
- **WHEN** a tool is called on a project that doesn't install that extension
- **THEN** the API answers 404, even if the repository installs it
