## ADDED Requirements

### Requirement: Releases are an extension

Releases SHALL be provided by an extension that can be installed on a repository and on its projects, each installation with its own versions and tags. Reading needs `read` and everything else needs `write`.

#### Scenario: A repository and a project

- **WHEN** both have the extension and the project publishes `0.1.0`
- **THEN** the tag names the project and the repository's list does not show it

### Requirement: Notes and the next version come from the commits

A draft without notes SHALL get notes from the commits since the previous release, grouped by what they change. A draft without a version SHALL get the next one those commits call for. On a project only commits that change its directory count.

#### Scenario: A feature

- **WHEN** a `feat` commit has landed since `1.2.3`
- **THEN** the next version is `1.3.0`

#### Scenario: Edited notes

- **WHEN** a draft whose notes a person edited moves to a newer commit
- **THEN** its notes stay as they are

### Requirement: Publishing creates the tag

Publishing SHALL create the version's tag at the draft's commit with the notes as its message. The release is published once the tag exists, and otherwise stays a draft that says why.

#### Scenario: The draft has moved

- **WHEN** `publish` names a commit and the draft is at another
- **THEN** it is refused as a conflict

### Requirement: Pushed tags are releases

The extension SHALL publish a version whose tag somebody pushes, follow a tag that is moved, and turn a release whose tag is deleted back into a draft.

#### Scenario: Tags from before

- **WHEN** the extension is installed on a repository that has tags of the configured form
- **THEN** each becomes a published release

### Requirement: The latest release can be relied on

`latest` SHALL answer with the highest published version that is neither a pre-release nor withdrawn.

#### Scenario: The newest is withdrawn

- **WHEN** somebody withdraws the latest release
- **THEN** the one before it is the latest and the withdrawn one's page says why
