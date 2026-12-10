# forge-hierarchy Specification

## Purpose
Orgs and repositories: how they are named, created and found, and who may call the forge API.

## Requirements

### Requirement: Slugs name orgs and repositories
An org or repository slug SHALL be 1 to 64 lowercase letters, digits and `-`, and SHALL NOT start or end with `-`.

#### Scenario: Invalid slug
- **WHEN** an org is created with the slug `Not Valid`
- **THEN** the API answers 400 and nothing is created

### Requirement: Creating an org or repository is idempotent
Creating an org, or a repository in an org, SHALL return the existing one when the slug is already taken, and SHALL create the repository on the Git host before the forge reports it.

#### Scenario: Org created twice
- **WHEN** `POST /-/api/orgs {"slug": "acme"}` is sent twice
- **THEN** both answers carry the same org id

#### Scenario: Repository created on the Git host
- **WHEN** `POST /-/api/orgs/acme/repos {"slug": "api"}` succeeds
- **THEN** the Git host has the repository `acme/api` and the answer carries its clone URL

#### Scenario: Unknown repository
- **WHEN** a client asks for `acme/nope`
- **THEN** the API answers 404

### Requirement: An owner deletes a repository or an empty group
`DELETE /-/api/tree/<path>` SHALL delete the repository at `path` with its Git host storage and every installation's data, or the group at `path` only when it has no children (409 otherwise), and record `repo.deleted` or `group.deleted` in the parent's log. The top level SHALL NOT be deleted (400). A deleted node's path SHALL be free: a node created there later is a new node with a new id and Git host location. A deletion that fails part way SHALL leave the node listed, and repeating it SHALL resume it.

#### Scenario: Repository deleted
- **WHEN** an owner deletes `attic/old`
- **THEN** the answer is 204, the Git host no longer has its location, and `GET /-/api/tree/attic/old` answers 404

#### Scenario: Group with children
- **WHEN** an owner deletes the group `attic` while it holds a repository
- **THEN** the answer is 409 and nothing is deleted

#### Scenario: Path reused
- **WHEN** a repository is created at a deleted repository's path
- **THEN** it has a new id and Git host location and none of the old repository's data

### Requirement: A forge id separates forges sharing a Rivet namespace
The forge's singleton actors (the forge actor, its subscribers and the `identity` actor) SHALL be keyed by the forge id (`TARTAN_FORGE_ID`, default `forge`), so several forges can share one Rivet namespace.

#### Scenario: Two forges, one engine
- **WHEN** two forges with different ids run against the same Rivet engine
- **THEN** neither sees the other's orgs or subscribers

#### Scenario: Separate identity state
- **WHEN** two forges with different ids run against the same Rivet engine
- **THEN** a session or token created on one is not accepted by the other
