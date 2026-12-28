## Purpose

Provide GitHub-backed sessions, OpenID Connect client sign-in and a separate mobile session endpoint.

## ADDED Requirements

### Requirement: Constrain native authorization

The authorize route SHALL require GET. Mobile and kubectl requests SHALL supply single values for client, redirect, code response type, S256 method and a 43-character base64url challenge. Kubectl SHALL use the registered loopback address on port 18000.

#### Scenario: Ambiguous redirect

- **WHEN** a native request repeats the redirect parameter
- **THEN** the wrapper responds 400 before handing the request to Better Auth
- **AND** a POST to authorize returns 405 with GET allowed

### Requirement: Report verified login according to client

Tartan user information SHALL omit both username aliases when GitHub cannot confirm a login. A successful refresh SHALL supply the current login.

#### Scenario: Stored name is stale

- **WHEN** a user has a saved login but GitHub lookup fails for Tartan
- **THEN** no saved name is emitted in either username field
- **AND** a subsequent successful refresh can provide both fields

### Requirement: Scope mobile sessions

`GET /api/mobile/session` SHALL resolve only unexpired mobile tokens for an enabled mobile application. DELETE SHALL remove the matching mobile access and refresh pair and acknowledge a well-formed request even if no row matched.

#### Scenario: Sign out twice

- **WHEN** a valid mobile token is deleted twice and queried again
- **THEN** both deletes report revoked and the final GET returns 401
- **AND** an access token belonging only to a different application cannot resolve a mobile user
