## ADDED Requirements

### Requirement: Projects read from the repository's extensions
A call from a project's installation SHALL reach the repository's installation of the named extension when the project has none, for tools with the access `read` only, with the same permissions as any other call. When the project has its own, the call SHALL reach that one.

#### Scenario: Pull requests from a project
- **WHEN** OpenSpec on a project calls Pull requests' `list`, which only the repository has installed
- **THEN** it gets the repository's pull requests

#### Scenario: Write
- **WHEN** a project's extension calls a write tool of an extension that only the repository has
- **THEN** the call is refused
