## Purpose

Run the two embedded PKCE course examples in a browser WebContainer from bundled demo files.

## ADDED Requirements

### Requirement: Resolve a bundled lesson before booting

The embed SHALL render an error for missing course or demo identifiers or an unsuccessful lookup. Only a resolved demo SHALL supply a client instance with bundled files and a start command.

#### Scenario: Missing demo

- **WHEN** the URL has a course but neither demo nor resource
- **THEN** the page presents an error and a way back without booting the container

### Requirement: Serve the working example's callback

The oauth-pkce-demo JavaScript server SHALL return the client HTML at the root and for a URL containing the code query marker, supply the JavaScript and stylesheet assets and reject unknown paths.

#### Scenario: Provider returns a code

- **WHEN** a local GET requests the root with a synthetic code query
- **THEN** the HTML matches the root document and the client can load both assets
- **AND** an unrelated path without the marker returns 404
