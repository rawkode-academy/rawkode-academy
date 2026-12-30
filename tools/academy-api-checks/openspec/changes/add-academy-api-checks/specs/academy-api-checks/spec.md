## Purpose

Fail when the gateway's video or people list is missing, too short or has repeated ids, which the website build accepts silently.

## ADDED Requirements

### Requirement: Run with one command and no secrets

`cuenv task check` in `tools/academy-api-checks` SHALL run every saved request against the Production environment (`https://api.rawkode.academy/`) using only the tools of the project's pinned dev shell. It SHALL need no credential.

#### Scenario: Everything passes

- **WHEN** both lists meet their floors and have no repeated ids
- **THEN** the task prints one line per request and exits 0

#### Scenario: Unknown environment

- **WHEN** the task names an environment the workspace does not have
- **THEN** it exits 2 without sending a request

### Requirement: Read-only requests

Every saved request SHALL be a GraphQL query selecting only fields the website's own queries select. The workspace SHALL contain no mutation, subscription or authentication.

#### Scenario: Review

- **WHEN** a request file contains `mutation` or an auth type other than none
- **THEN** reviewers reject the change

### Requirement: Fail on a missing or short list

The Videos and People requests SHALL fail when their list is missing, null or shorter than the floor in the environment file. The floors SHALL be environment values, not script text.

#### Scenario: Emptied list

- **WHEN** `allPeople` returns an empty list
- **THEN** the People request fails and names the floor

#### Scenario: Floor raised

- **WHEN** `minVideos` is set above the number of videos returned
- **THEN** the Videos request fails

### Requirement: Fail on repeated ids

The Videos request SHALL fail when two videos share an id or a slug, and the People request when two people share an id.

#### Scenario: Duplicate slug

- **WHEN** two videos have the slug `a`
- **THEN** the Videos request fails

### Requirement: Pinned tool

The project's `flake.nix` SHALL fetch Kurlo by version and content hash.

#### Scenario: Changed tarball

- **WHEN** the published tarball differs from the hash in the flake
- **THEN** the Nix build fails
