## Purpose

Manage application-specific access and organisation membership and expose the resulting claims to consumers.

## ADDED Requirements

### Requirement: Validate the administrator and assignment

Admin assignment creation SHALL reject an absent session with 401, a signed-in non-admin with 403, unregistered client-role pairs or invalid expiry with 400 and missing users with 404.

#### Scenario: Wrong application role

- **WHEN** an administrator submits a portal-specific role for a different registered application
- **THEN** the request returns 400 without granting access or removing existing tokens

### Requirement: Emit only current client roles

The claim lookup SHALL order and deduplicate roles with no expiry or future expiry for the exact user and client. Nonempty roles SHALL be separate arrays under roles, groups and the namespaced role claim, accompanied by the namespaced client ID.

#### Scenario: Expired and unrelated grants

- **WHEN** one active role belongs to this client, a second has expired and a third belongs to another client
- **THEN** only the active role appears under all three names
- **AND** without an active role the helper contributes no access claims

### Requirement: Handle future members

An administrator adding a GitHub identity SHALL get immediate membership for a linked account or a pending membership for an unlinked one. Repeating a pending grant SHALL report the existing pending state.

#### Scenario: First sign-in

- **WHEN** the matching GitHub account signs in after a pending membership was created
- **THEN** the session hook attempts to create membership using the stable account ID
- **AND** a failure in this step is logged without failing sign-in
