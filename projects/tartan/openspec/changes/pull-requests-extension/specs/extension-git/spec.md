## ADDED Requirements

### Requirement: Extensions read refs with permission

The forge SHALL let an extension whose manifest lists `read` in `permissions.git` resolve a full ref name and ask whether one commit is an ancestor of another, in its own repository only.

#### Scenario: Without the permission

- **WHEN** a component imports `git` and its manifest does not ask for any Git permission
- **THEN** the package is refused

### Requirement: Extensions ask for a branch update

The forge SHALL let an extension whose manifest lists `update` in `permissions.git` ask, from a write tool or an action, for one branch to land on another by rebase, squash or fast-forward. The person calling MUST hold `write` on the repository and the installation MUST be on the repository.

#### Scenario: The call fails

- **WHEN** a call asks for an update and then returns an error
- **THEN** no branch moves

#### Scenario: A branch moved

- **WHEN** either branch is not at the commit the request names
- **THEN** no branch moves and the extension receives `git.updated` with a refusal

#### Scenario: A rebase

- **WHEN** a rebase of a branch that is behind its target succeeds
- **THEN** each commit is replayed on the target with its author and change id, without its signature
- **AND** the extension receives `git.updated` once, with the new commit

#### Scenario: A conflict

- **WHEN** the changes conflict
- **THEN** no branch moves and the refusal names the files
