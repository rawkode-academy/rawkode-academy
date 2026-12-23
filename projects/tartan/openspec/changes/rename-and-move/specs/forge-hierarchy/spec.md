## ADDED Requirements

### Requirement: An owner renames and moves groups and repositories
A forge owner with a browser session SHALL be able to give a group or repository another address with `POST /-/api/moves {"from", "to"}`. The node and everything below it SHALL keep their ids, Git storage, extension data, builds, settings and access. Missing groups on the way to the new address SHALL be created. Access tokens, `tt` sessions and MCP SHALL be refused (403), also an owner's.

#### Scenario: Repository renamed
- **WHEN** an owner moves `cuenv/cuenv` to `cuenv/monorepo`
- **THEN** `cuenv/monorepo` has the id and Git location that `cuenv/cuenv` had, and `cuenv/cuenv` answers 404

#### Scenario: Repository moved below its own address
- **WHEN** an owner moves the top-level repository `academy` to `academy/monorepo`
- **THEN** `academy` is a group that holds the repository, with its old id

#### Scenario: Group moved
- **WHEN** an owner moves the group `korora` to `applications/korora`
- **THEN** `applications` exists, and every group and repository that was below `korora` is at the same place below `applications/korora`

#### Scenario: Access token
- **WHEN** a request with an owner's access token starts a move
- **THEN** the answer is 403 and nothing moves

### Requirement: Impossible moves are refused and change nothing
The forge SHALL refuse a new address that is taken (409), that is below a repository or below the moving group itself, or that makes any address invalid or longer than 1024 bytes (400), and any move while another one runs (409). `POST /-/api/moves/preview` SHALL answer the same refusals, and otherwise every address that would change, the groups that would be created or deleted and the number of running builds, without changing anything.

#### Scenario: Address taken
- **WHEN** an owner moves `one/repo` to `one/two`, which exists
- **THEN** the answer is 409 and both are where they were

#### Scenario: Group into itself
- **WHEN** an owner moves `one` to `one/two/one`
- **THEN** the answer is 400

### Requirement: Groups that a move leaves stay
A group SHALL stay when a node leaves it, also when it is then empty. When the node takes the address of a group it is in, that group and those between them SHALL be deleted if they hold nothing but the node, and the move SHALL be refused (409) otherwise.

#### Scenario: Moved back
- **WHEN** `academy/monorepo` is the only thing in `academy` and an owner moves it to `academy`
- **THEN** `academy` is the repository again, with its id

#### Scenario: Something beside it
- **WHEN** `academy` also holds `academy/notes` and an owner moves `academy/monorepo` to `academy`
- **THEN** the answer is 409

### Requirement: A move waits for running builds
A move SHALL hold new builds of the repositories that move and wait for running ones before any address changes. It SHALL be possible to cancel it until then, which leaves everything as it was and lets builds go on. The held builds SHALL start once the move is done.

#### Scenario: Build running
- **WHEN** a move of `builds/app` starts while a build of it runs
- **THEN** the move is `waiting` until the build has ended, and a build that is asked for meanwhile starts after the move

#### Scenario: Cancelled
- **WHEN** an owner cancels a move that waits
- **THEN** the repository keeps its address and the new one is free

### Requirement: An interrupted move is finished
A move that stops at any step SHALL go on from there without anybody's help, and SHALL be recorded with both addresses and the account that asked for it. Each node whose address changed SHALL record `repo.moved` or `group.moved` once.

#### Scenario: Forge stops part way
- **WHEN** the forge actor stops after the node left its old parent
- **THEN** the move goes on when it runs again, and the node is at its new address

### Requirement: Open issues count where the node is
After a move the node's open issues SHALL count toward the groups above its new address and no longer toward those above its old one, also after it moved back.

#### Scenario: There and back
- **WHEN** a repository with two open issues moves from `acme` to `globex`, gets a third, and moves back
- **THEN** `acme` counts three and `globex` none
