## Purpose

Authenticate the Flutter client against Academy Identity and recover from credential rotation, connectivity failures and sign-out.

## ADDED Requirements

### Requirement: Share a rotating refresh

Concurrent unauthorised calls using the same credential SHALL share the pending refresh or reuse the already rotated token. Each request SHALL retry at most once. A remaining 401 SHALL trigger sign-out.

#### Scenario: Two requests expire together

- **WHEN** two requests made with the old bearer return 401 and one refresh succeeds
- **THEN** both retries use the replacement credential and only one refresh operation is needed

#### Scenario: Temporary identity outage

- **WHEN** refresh raises a transient service exception
- **THEN** the caller receives a retryable error and the saved pair is retained

### Requirement: Complete local sign-out independently

Sign-out SHALL attempt deletion of the current mobile session and clear both current and legacy local keys even when revocation fails. A local deletion failure SHALL be exposed for retry.

#### Scenario: Rotation in progress

- **WHEN** the user signs out during a successful refresh
- **THEN** revocation targets the rotated token and the old request cannot restore the signed-in profile

#### Scenario: Remote timeout

- **WHEN** the remote DELETE times out and local removal succeeds
- **THEN** the account becomes signed out and the operation reports unsuccessful remote revocation
