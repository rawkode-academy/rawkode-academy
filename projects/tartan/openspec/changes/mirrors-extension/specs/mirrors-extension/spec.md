## ADDED Requirements

### Requirement: Mirrors are configured in the installation's settings
The Mirrors extension (`mirrors.tartan.rawkode.academy`) SHALL read `settings.mirrors: <name>: {url, force?: bool = false, prune?: bool = false}`. Names SHALL be lower-case letters, digits and `-`, starting with a letter, at most 32 characters. URLs SHALL be SSH remotes. Invalid settings SHALL fail `init` with a message naming the mirror.

#### Scenario: Monorepo mirror
- **WHEN** `tartan.cue` installs Mirrors with `settings: mirrors: github: url: "git@github.com:rawkode-academy/rawkode-academy.git"`
- **THEN** the repository has one mirror, `github`, not forced and not pruning

### Requirement: Each mirror has a deploy key
For each mirror, the extension SHALL use the installation key named after the mirror and show its public key, so an admin of the mirror can add it as a deploy key with write access.

#### Scenario: Key shown
- **WHEN** a repository's overview is opened
- **THEN** the Mirrors card shows each mirror's `ssh-ed25519` key with a copy button

### Requirement: Every push is mirrored without losing commits
On `ref.updated` for a branch or tag, the extension SHALL request a `git-push` of that ref to every mirror. Without `force`, an update SHALL carry the event's old sha as the expected old sha, so a branch moves only forward or from the commit it had, and a ref the mirror has moved is reported, not overwritten. Deleted refs SHALL be deleted on the mirror only for deletions seen while installed, or always with `prune`.

#### Scenario: Commit pushed to the mirror directly
- **WHEN** GitHub's `main` has a commit Tartan's `main` lacks and Tartan's `main` moves
- **THEN** the mirror's `main` is unchanged and the mirror's status is `diverged` naming `refs/heads/main`

### Requirement: Mirrors catch up on a timer
Every 10 minutes the extension SHALL list refs with `git.refs()` and push any branch or tag whose last confirmed sha on the mirror differs.

#### Scenario: Missed event
- **WHEN** a push happened while the forge was down
- **THEN** the next sweep pushes it

### Requirement: Mirror status is visible
The extension SHALL keep, per mirror, a state of `pending`, `synced`, `diverged`, `failed` or `egress_denied`, the time of the last result, the refs updated and the refs rejected with reasons. A `failed` push whose error mentions `publickey` SHALL say to add the deploy key. It SHALL show these in the Mirrors card and a `status` tool, and emit `mirror.synced`, `mirror.diverged` and `mirror.failed`.

#### Scenario: Deploy key not added
- **WHEN** GitHub refuses the key
- **THEN** the card shows `failed` with a reminder to add the deploy key with write access
