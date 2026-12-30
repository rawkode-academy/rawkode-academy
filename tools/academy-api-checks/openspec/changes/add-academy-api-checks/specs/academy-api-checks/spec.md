## Purpose

Query the public gateway for the content the website builds from and fail when the answers are wrong.

## ADDED Requirements

### Requirement: Run with one command and no secrets

`cuenv task check` in `tools/academy-api-checks` SHALL run every saved request against the Production environment (`https://api.rawkode.academy/`) using only the tools of the project's pinned dev shell. It SHALL need no credential.

#### Scenario: Everything passes

- **WHEN** the gateway answers every request with valid data
- **THEN** the task prints one line per request and exits 0

#### Scenario: Unknown environment

- **WHEN** the task names an environment the workspace does not have
- **THEN** it exits 2 without sending a request

### Requirement: Read-only requests

Every saved request SHALL be a GraphQL query. The workspace SHALL contain no mutation, no subscription and no authentication.

#### Scenario: Review

- **WHEN** a request file contains `mutation` or an auth type other than none
- **THEN** reviewers reject the change

### Requirement: Check the answer, not the status

Each request SHALL fail when the response has a GraphQL `errors` member, when its list is shorter than its minimum, when ids repeat, or when a date does not parse.

#### Scenario: Partial failure behind a 200

- **WHEN** the gateway answers 200 with `errors` and `data: null`
- **THEN** the request fails and the failure shows the error message

#### Scenario: Emptied list

- **WHEN** `allPeople` returns an empty list
- **THEN** the People request fails with the minimum count named

### Requirement: Detect unresolved relations

The Videos request SHALL select `name` on each guest and each episode show, so a relation the owning service cannot resolve surfaces as a GraphQL error.

#### Scenario: Guest without a person

- **WHEN** a video lists a guest whose person the people service cannot resolve
- **THEN** the request fails and shows the gateway's error message

### Requirement: Pinned tool

`flakes/kurlo` SHALL fetch Kurlo by version and content hash, and SHALL build on every system the repository's other flakes support.

#### Scenario: Changed tarball

- **WHEN** the published tarball differs from the hash in the flake
- **THEN** the Nix build fails
