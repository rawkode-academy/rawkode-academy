## ADDED Requirements

### Requirement: Extensions list commits

The forge SHALL let an extension whose manifest lists `read` in `permissions.git` list the commits of its own repository that one commit has and another lacks, newest first, optionally only those that change a directory. It SHALL say when it left commits out.

#### Scenario: A directory

- **WHEN** an extension asks for the commits under a project's directory
- **THEN** commits that change nothing in it are left out

### Requirement: Extensions ask for a tag

The forge SHALL let an extension whose manifest lists `tag` in `permissions.git` ask, from a write tool or an action, for a new annotated tag. The person calling MUST hold `write` on the repository. The installation MAY be on a project. The extension SHALL receive `git.tagged` once.

#### Scenario: The tag exists

- **WHEN** the tag already exists
- **THEN** it does not change and the answer is a refusal with the code `tag_exists`

#### Scenario: A gate refuses

- **WHEN** an extension that gates ref updates vetoes the tag
- **THEN** no tag is created and the answer carries the gate's message

### Requirement: An installation knows where it is

The forge SHALL tell an installation its repository's path and, on a project, the project's name and root directory, in every call and event.

#### Scenario: An event on a project

- **WHEN** an event reaches an installation on a project
- **THEN** `host.installation` names that project
