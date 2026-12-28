## Purpose

Compose Academy subgraphs and resolve GraphQL requests across Worker service bindings with per-request identity.

## ADDED Requirements

### Requirement: Require a complete build

The collector SHALL fail after reporting a missing publisher or failed schema. Composition SHALL reject an empty input, invalid SDL or federation errors before writing a new supergraph.

#### Scenario: Stale game file

- **WHEN** a game schema was left in the staging directory before a successful full build
- **THEN** collection recreates the directory and the composed graph contains the 29 collected platform schemas without that leftover

### Requirement: Choose one authentication path

The plugin SHALL build anonymous context if the supplied authorization cannot be validated, even alongside valid cookies. For a valid cookie session it SHALL retain user identity when membership lookup fails.

#### Scenario: Both credentials supplied

- **WHEN** a request has a nonempty malformed Authorization value and a session cookie
- **THEN** the cookie is not used as a fallback and no gateway user headers are derived

#### Scenario: Partial identity response

- **WHEN** a valid session is returned but the membership request returns 503
- **THEN** the user's ID reaches the subgraph and organisation headers are absent

### Requirement: Use the named transport

The transport SHALL send a POST through the mapped Worker with variables defaulting to an empty object. It SHALL reject an unknown name or missing binding without attempting a public URL.

#### Scenario: Verified bearer

- **WHEN** userinfo includes a valid subject, one string role, one valid organisation and malformed list entries
- **THEN** the mapped Worker gets the subject, the string role and only the valid organisation
- **AND** the original bearer and any caller-supplied gateway identity headers are not copied
