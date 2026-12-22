## ADDED Requirements

### Requirement: Pull requests are an extension

Pull requests SHALL be provided by an extension that people and agents use with the same operations: `open`, `edit`, `ready`, `draft`, `close`, `reopen` and `merge`, which need `write`, and `list` and `get`, which need `read`.

#### Scenario: A draft

- **WHEN** somebody asks to land a draft
- **THEN** it is refused until the pull request is marked ready

### Requirement: A pull request follows its branches

The extension SHALL record a push to the head branch, close the pull request when that branch is deleted unmerged, and mark it merged when its head commit reaches the base by a push.

#### Scenario: A stacked pull request

- **WHEN** a branch that other pull requests target lands
- **THEN** those pull requests target the branch it landed on

### Requirement: Protected branches take pull requests only

The extension SHALL refuse a push that creates, moves or deletes a branch listed in its `protected` setting. People who hold `admin` are exempt unless `admins_may_push` is false.

#### Scenario: An agent pushes to main

- **WHEN** an agent signed in through MCP pushes to a protected `main`, acting for an administrator
- **THEN** the push is refused with a message that asks for a pull request

### Requirement: Required checks

The extension SHALL refuse to land a pull request on a protected branch until each pipeline in its `checks` setting has passed, or had nothing to do, on the head commit. It SHALL count only runs that a push to the head branch started.

#### Scenario: A failure is not cleared by an unrelated push

- **WHEN** a branch's first push fails a required check and its second push changes nothing the pipeline reads
- **THEN** the pipeline runs again, because the whole branch is compared with `main`

#### Scenario: CI is still running

- **WHEN** somebody asks to land a pull request whose required check is queued or running
- **THEN** it is refused as a conflict that names the check

### Requirement: What was reviewed is what lands

The extension SHALL refuse to land a pull request whose head is not the commit the caller names, or not the one the pull request shows when none is named.

#### Scenario: A late push

- **WHEN** `merge` names a commit and the head branch has moved since
- **THEN** it is refused as a conflict

### Requirement: Core's drafts are taken over

The extension SHALL take over the drafts that core announced before or after its installation, with their numbers, and bring each up to date with its branch.

#### Scenario: Drafts from before the installation

- **WHEN** the extension is installed on a repository with three drafts, of which one landed, one lost its branch and one was pushed to
- **THEN** they are pull requests 1 to 3: merged, closed, and a draft at the pushed commit
- **AND** the next pull request opened is number 4

### Requirement: Pull requests from other repositories

The extension SHALL open a pull request for a branch of another public repository given its address, for anybody who holds `participate`. Its author and people who hold `write` SHALL be able to edit, close, reopen and fetch it again. The branch SHALL be copied when the pull request opens and when somebody asks, not by itself.

#### Scenario: The branch cannot be read

- **WHEN** the first fetch fails
- **THEN** the pull request closes and shows why

#### Scenario: It lands

- **WHEN** somebody who holds `write` lands it
- **THEN** its commits reach the base branch as a branch's would

### Requirement: Approval before CI

CI SHALL NOT run a commit from another repository until somebody who holds `write` approves that commit in the pull request. Each further commit SHALL need its own approval, whoever opened the pull request.

#### Scenario: More is pushed after an approval

- **WHEN** an approved pull request is fetched again and has a new commit
- **THEN** CI does not run it, required checks are unmet, and the page asks for approval

#### Scenario: A push around the approval

- **WHEN** anybody pushes to a ref under `refs/pulls/`
- **THEN** the push is refused
