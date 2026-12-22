## ADDED Requirements

### Requirement: Extensions read refs with permission

The forge SHALL let an extension whose manifest lists `read` in `permissions.git` resolve a full ref name and ask whether one commit is an ancestor of another, in its own repository only.

#### Scenario: Without the permission

- **WHEN** a component imports `git` and its manifest does not ask for any Git permission
- **THEN** the package is refused

### Requirement: Extensions gate ref updates

The forge SHALL ask each extension on the repository whose manifest lists `ref.update` in `gates` before it forwards a push and before it runs another extension's branch update. A veto SHALL refuse every ref of the push and its message SHALL reach the Git client.

#### Scenario: One ref of several is refused

- **WHEN** a push moves two branches and an extension vetoes it for one of them
- **THEN** neither branch moves

#### Scenario: A gate fails

- **WHEN** an extension that gates ref updates cannot answer
- **THEN** the push is refused, unless the person pushing holds `admin`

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

### Requirement: Extensions copy a branch of another repository

The forge SHALL let an extension whose manifest lists `fetch` in `permissions.git` ask for a branch of another repository to be copied to `refs/pulls/<name>/head`. The person calling MUST hold `participate` and the installation MUST be on the repository. The forge SHALL send no credentials, use HTTPS on its usual port, connect only to public addresses it resolved itself, follow no redirect, and bound the time, memory and size of the transfer. The extension SHALL receive `git.fetched` once.

#### Scenario: A server on a private network

- **WHEN** the address is, or its name resolves only to, an address that is not public
- **THEN** nothing is contacted and the extension receives a refusal

#### Scenario: A slow server

- **WHEN** the other server takes minutes to answer
- **THEN** branch updates of the repository still run

#### Scenario: An unrelated branch

- **WHEN** the branch shares no history with the branch it is meant for
- **THEN** no ref moves and the extension receives a refusal

### Requirement: CI runs a fetched commit only once approved

A fetched commit SHALL NOT start CI. The forge SHALL let an extension with `fetch` approve one commit for a person who holds `write`, and SHALL then run CI for `refs/pulls/<name>/checks` with the trust tier `untrusted`. Images such a run builds SHALL NOT be promoted.

#### Scenario: The branch moved since

- **WHEN** an approval names a commit that `refs/pulls/<name>/head` no longer holds
- **THEN** no run starts and the extension receives a refusal
