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

### Requirement: What was reviewed is what lands

The extension SHALL refuse to land a pull request whose head is not the commit the caller names, or not the one the pull request shows when none is named.

#### Scenario: A late push

- **WHEN** `merge` names a commit and the head branch has moved since
- **THEN** it is refused as a conflict
