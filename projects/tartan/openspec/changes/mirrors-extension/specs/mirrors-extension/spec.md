## ADDED Requirements

### Requirement: Mirrors are configured in the repository's CUE
The extension SHALL read `settings.mirrors: <name>: {url, push?, branches?, host_key?}` from the repository's `tartan.cue`. `url` SHALL be an SSH remote. `push` SHALL be `"fast-forward"`, `"force-with-lease"` or `"force"`, and `"fast-forward"` when left out. Invalid settings SHALL be refused with a message naming the mirror.

#### Scenario: One line for GitHub
- **WHEN** the settings are `mirrors: github: url: "git@github.com:acme/web.git"`
- **THEN** the repository has one fast-forward mirror and no other configuration is needed

### Requirement: A mirror copies only the branches it names
The extension SHALL copy the branches that match `branches`, or only the default branch when it is left out or empty, and the tags of commits on them. An entry SHALL be a branch name or the start of some followed by `*`. Other branches and tags SHALL be neither copied nor deleted on the mirror.

#### Scenario: No branches listed
- **WHEN** a mirror has no `branches` and someone pushes `feature` and a tag on it
- **THEN** neither reaches the mirror, and `main` is copied as before

#### Scenario: Branches by their start
- **WHEN** `branches` is `["main", "release/*"]` and `release/2.0` is pushed
- **THEN** it is copied

#### Scenario: Branch taken off the list
- **WHEN** a copied branch is taken off the list
- **THEN** it stays on the mirror as it was, also with `push: "force"`

### Requirement: Fast-forward mirrors reject conflicts
With `push: "fast-forward"`, the extension SHALL add branches and tags and move branches forward. It SHALL NOT overwrite or delete anything on the mirror.

#### Scenario: Commit made on the mirror
- **WHEN** GitHub's `main` has a commit Tartan's `main` lacks
- **THEN** GitHub's `main` is unchanged, the mirror is `diverged` naming `main`, and other branches are still pushed

#### Scenario: Branch deleted in Tartan
- **WHEN** a branch is deleted in Tartan
- **THEN** it stays on the mirror

### Requirement: Force-with-lease mirrors follow rebases
With `push: "force-with-lease"`, the extension SHALL also copy rewritten branches, moved tags and deletions, each only if the mirror still holds the sha it last confirmed for that ref. The extension SHALL keep confirmed shas across restarts. An update with no confirmed sha, or whose lease is refused, SHALL be pushed plainly. A deletion SHALL NOT be sent without its lease.

#### Scenario: Branch rebased in Tartan
- **WHEN** a branch is rebased in Tartan and GitHub still holds the commit Tartan last pushed
- **THEN** GitHub's branch becomes the rebased one

#### Scenario: Branch also changed on the mirror
- **WHEN** a branch is rebased in Tartan and someone pushed a commit to it on GitHub
- **THEN** GitHub's branch is unchanged and the mirror is `diverged` naming it

#### Scenario: Tartan caught up with the mirror
- **WHEN** GitHub holds a commit Tartan never pushed, and Tartan's branch now contains it
- **THEN** GitHub's branch moves forward

#### Scenario: Branch deleted in Tartan
- **WHEN** a branch is deleted in Tartan and GitHub still holds the commit Tartan last pushed
- **THEN** it is deleted on GitHub

### Requirement: Force mirrors are exact copies
With `push: "force"`, the extension SHALL overwrite the branches and tags it copies and delete the tags and covered branches the repository lacks.

#### Scenario: Commit made on the mirror
- **WHEN** GitHub's `main` has a commit Tartan's `main` lacks
- **THEN** GitHub's `main` becomes Tartan's

### Requirement: Mirrors stay in step
The extension SHALL push after every update of a tag or a branch it copies, and every 10 minutes SHALL push everything again to catch up.

#### Scenario: Missed push
- **WHEN** a branch moved while the forge was down
- **THEN** the next sweep pushes it

### Requirement: Status is in Settings
The repository's Settings tab SHALL show each mirror's deploy key, branches, push mode, state, last attempt, last time in step, and each refused branch with its time, reason and the server's error lines. A `status` tool SHALL return the same through the hosted MCP.

#### Scenario: Deploy key missing
- **WHEN** GitHub refuses the key
- **THEN** the mirror is `failed` with a reminder to add the deploy key with write access
