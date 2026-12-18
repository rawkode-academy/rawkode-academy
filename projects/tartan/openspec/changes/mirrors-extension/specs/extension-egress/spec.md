## ADDED Requirements

### Requirement: Egress only to allowed hosts
The host SHALL let an installation reach a destination only if its host and port match an entry of the extension manifest's `permissions.egress` and an entry of the deployment's `extensions: "<id>": egress` in `forge.cue`. An entry SHALL be `host:port` or `*.domain:port`. A repository's `tartan.cue` SHALL NOT add egress. With no deployment grant, the extension SHALL have no egress.

#### Scenario: Allowed by both
- **WHEN** the manifest and `forge.cue` both list `github.com:22` and the extension pushes to `git@github.com:acme/web.git`
- **THEN** the push runs

#### Scenario: Allowed by the manifest only
- **WHEN** the manifest lists `*.gitlab.com:22`, `forge.cue` lists only `github.com:22`, and the extension pushes to `git@gitlab.com:acme/web.git`
- **THEN** the push is refused with `egress_denied`

### Requirement: Extensions push Git through an effect
The world SHALL provide `effects.git-push(job, url, updates, key)`, applied only if the call succeeds. `url` SHALL be an SSH remote (`user@host:path` or `ssh://[user@]host[:port]/path`). Each update SHALL name a ref under `refs/heads/` or `refs/tags/`, a new sha or deletion, and optionally the expected old sha.

#### Scenario: Effect from a failed call
- **WHEN** a call requests a push and then returns an error
- **THEN** no push runs

### Requirement: Pushes check host keys
The host SHALL check the server's host key against GitHub's published keys and the deployment's `known_hosts`, and SHALL NOT contact a destination without a known host key or outside the egress allow list.

#### Scenario: Unknown host key
- **WHEN** the destination's host is allowed but has no known host key
- **THEN** nothing is contacted and the result's error says so

### Requirement: Pushes are per ref and leased
The host SHALL push with the installation's key `key`, one ref at a time and never atomically, using `--force-with-lease` for updates that name an expected old sha.

#### Scenario: Lease refused
- **WHEN** an update's expected old sha is not the remote's
- **THEN** that ref is rejected with Git's reason and the other refs are still pushed

### Requirement: Push results return as events
The host SHALL deliver `git.pushed {job, url, updated, rejected: [{ref, reason}], error}` to the installation that requested the push, through normal at-least-once event delivery. A push SHALL finish or fail within 15 minutes.

#### Scenario: Result delivered
- **WHEN** a push finishes
- **THEN** the installation's `on-event` receives `git.pushed` with the same `job`

### Requirement: Extensions can list refs
The world SHALL provide `git.refs() -> list<ref>` returning the name and sha of each `refs/heads/*` and `refs/tags/*` of the installation's repository, at most 10 000. It SHALL be refused during `render` and `provide-context`, and need the `git.read` permission.

#### Scenario: Sweep
- **WHEN** a timer handler calls `git.refs()`
- **THEN** it gets every branch and tag head

### Requirement: Push and egress need declared permissions
A component that calls `git-push` SHALL declare `git.push` and a non-empty `egress` in its manifest, or publishing SHALL be refused.

#### Scenario: Push without egress
- **WHEN** a module declares `git.push` with no `egress`
- **THEN** publishing is refused
