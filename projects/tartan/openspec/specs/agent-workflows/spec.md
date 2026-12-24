# Agent workflows

## Purpose

Developers, product teams and agents need to coordinate work in a monorepo without
mixing installations or losing the relationship between decisions and commits.

## Requirements

### Requirement: Discovery and execution share the same boundary

Tartan SHALL list tools from enabled installations in the requested repository or
project, filtered by caller rights. Calls bound to a discovered installation and
package digest MUST fail on replacement. Read-only calls MUST use at most read rights.

#### Scenario: Upgrade between discovery and invocation

- **WHEN** the component changes after discovery
- **THEN** invoking with the old pin returns a conflict and cannot run the new component

#### Scenario: Agent with a write credential

- **GIVEN** a server started with a repository token and only Delivery's claim tool allowed for writes
- **WHEN** the client lists or calls tools
- **THEN** only reads and that exact mutation are available, subject to the token's rights
- **AND** no RPC can change the forge, credentials, repository or project

### Requirement: Event pages have a source and a cursor

A reader SHALL be able to resume after a sequence on a specific actor log. An
installation's feed MUST omit the event payload. The latest window SHALL explicitly
signal omitted earlier events.

#### Scenario: A repository path is reused

- **WHEN** the next page is requested with a cursor from a previous actor at that path
- **THEN** Tartan returns a conflict so the reader can start over

### Requirement: Impact reflects applied project roots

For a Git commit the forge SHALL compare paths against its first parent, or the empty
tree for an initial commit, and attribute each path to its nearest project root in
the applied configuration. Results SHALL identify the applied commit when known.

#### Scenario: Moving a file between projects

- **WHEN** the source and destination have different project roots
- **THEN** both projects are touched
- **AND** a query for the destination project omits paths in the source project

### Requirement: Reviews follow observed branch heads

A review SHALL identify one observed branch and commit. Only one active request may
exist for a branch in a scope. A decision MUST come from a different account.
For a nominated review only that participant may decide. For an unassigned
review only a writer may decide. Feedback SHALL require the expected version.

#### Scenario: A participant reviews work without administration rights

- **WHEN** a writer nominates another account and the participant signs in
- **THEN** the active request appears under Assigned to me and in their inbox
- **AND** the nominee can approve or request changes without receiving other write rights
- **AND** the requester receives the decision in their inbox

#### Scenario: An extension addresses a notification

- **WHEN** an authenticated action names recipients and a summary in an event
- **THEN** the host derives attribution, installation, repository and project
- **AND** the inbox omits the other recipients and private event data
- **AND** the actor receives no notification for their own action

#### Scenario: Token on the requester's account

- **WHEN** the requester's agent tries to approve or request changes
- **THEN** Reviews denies the decision and preserves the version

#### Scenario: Branch reset

- **WHEN** a branch moves or is deleted and later points at the same commit
- **THEN** the original review remains superseded

### Requirement: Plans and release history are scoped and replay-safe

Delivery SHALL consume the newest version of issue and review snapshots in its
installation scope. Each work item SHALL have at most one claimant. Every plan change,
claim, release and new run report SHALL require the current work version and record
the acting account and any agent. Closing an issue SHALL clear the claim.

#### Scenario: Retry after rollback

- **GIVEN** a successful production run followed by a rollback
- **WHEN** the earlier report is retried with its original evidence
- **THEN** no new event is emitted and the rollback remains current
- **AND** conflicting evidence for the same issue, stage and run URL is rejected

#### Scenario: Independent project queues

- **GIVEN** a repository and one of its projects both have an issue numbered seven
- **WHEN** a review in the project links to issue seven
- **THEN** it appears only on the project's work item

### Requirement: Show the state of project discovery

The forge SHALL expose the checked head and the source of its cuenv project map
separately. A status report MUST distinguish pending, ready, incomplete and
unsuccessful scans, and shall keep diagnostics bounded. A re-evaluated project
map emits `projects.indexed` with the commit, count and problem count.

#### Scenario: Project configuration lags the Git push

- **WHEN** the root is configured but project discovery is still pending
- **THEN** the agent sees that projects are unconfirmed and the overview checks for completion
- **AND** a completed scan refreshes the visible list without a reimport

#### Scenario: Unchanged CUE

- **WHEN** a code-only push reuses the existing map
- **THEN** the status records the new checked head and keeps the original map commit
- **AND** warnings from the checked map are preserved

### Requirement: Delegate one pinned operation

A writer's session MAY issue a token limited to read access to one exact repository
and one additional mutation. The forge MUST check the repository, project, extension,
tool, installation identity, component digest and current rights on use. Existing
tokens without a grant retain their scopes.

#### Scenario: A tool-specific token is used directly

- **GIVEN** a token for Delivery's claim tool in a project
- **WHEN** a program calls the project's claim tool directly
- **THEN** it can claim eligible work with the token's own identity
- **AND** the same operation at repository scope, other mutations, Git writes,
  UI actions and token creation are refused
- **AND** a call from the granted tool to another extension retains only read access

#### Scenario: A package changes

- **WHEN** the installation or its component changes after the grant is issued
- **THEN** the old grant can no longer invoke the mutation
- **AND** a concurrent change is checked under the installation's execution lock

#### Scenario: Secret handling

- **WHEN** a writer creates a grant from the web UI
- **THEN** the configuration references an environment variable
- **AND** only the separate one-time secret display contains the token

### Requirement: Hosted MCP

The forge MUST serve MCP only at its own `/mcp` endpoint with OAuth.
A sign-in MUST use PKCE and return only to an address the deployment lists. A listed local address
(`http` on `127.0.0.1`, `[::1]` or `localhost`) without a port MUST admit any port and MUST match
exactly otherwise. The consent page MUST say where access goes and MUST NOT show the name a client
claims.

#### Scenario: A program on the person's computer signs in

- **GIVEN** a deployment that lists `http://127.0.0.1/callback`
- **WHEN** a client asks to return to `http://127.0.0.1:40575/callback`
- **THEN** the consent page says that access goes to a program on the person's computer, and its port
- **AND** the code is redeemed only with that same address and the client's PKCE verifier

#### Scenario: A client registers several addresses

- **WHEN** a client registers local, app-link and web addresses together
- **THEN** the answer holds only those the deployment lists
- **AND** the forge refuses the registration when none is listed

### Requirement: MCP grant scope

An MCP grant MUST reach repository reads, extension renders and extension tool calls through
the tree API, with the account's current rights narrowed to the granted scope and never
administration.

#### Scenario: A read grant calls a write tool

- **GIVEN** a client granted `repo:read`
- **WHEN** it calls an extension tool that declares `write` access
- **THEN** the forge refuses the call
- **AND** read tools run read-only even under a `repo:write` grant

#### Scenario: A grant reaches beyond the repository

- **WHEN** an MCP grant calls account, token, subscriber or administration routes
- **THEN** the forge refuses it whatever the account may do in the browser

### Requirement: MCP event delivery

The server SHOULD offer MCP Events with poll delivery over the repository and extension event
feeds. When a dedicated webhook key is configured, it MUST also offer signed webhook delivery
over the same authenticated `/mcp` endpoint. The forge MUST encrypt callback URLs and signing
keys at rest. Each subscription MUST be scoped to the authorized account, source and filters.

#### Scenario: An agent polls events

- **WHEN** a client polls `repository.event` with no cursor
- **THEN** it receives no events and a cursor at the newest event
- **AND** later polls return events after that cursor, oldest first
- **AND** a changed event source resumes from now with `truncated` set

#### Scenario: A cloud task subscribes to a branch, pull or build

- **WHEN** a client lists events with webhook delivery enabled
- **THEN** it sees typed events and filter schemas for default branch updates and pull requests
- **AND** a grant that can read builds can also subscribe to CI run creation and attempt completion
- **WHEN** the client subscribes with an authorized repository and valid filters
- **THEN** the forge verifies the public HTTPS callback with a signed, single-use challenge
- **AND** every connection uses only validated public addresses and rejects redirects
- **AND** the forge delivers only matching identifiers, refs, commits and status from the source record

#### Scenario: A receiver is unavailable during a push

- **WHEN** delivery fails transiently
- **THEN** Git and CI continue independently and the forge retries with bounded backoff
- **AND** retries use the same event ID and a fresh Standard Webhooks signature
- **AND** a restart resumes from durable progress without skipping the pending event
- **AND** refreshing with the same account, URL, event and arguments preserves the subscription and progress

#### Scenario: A subscription ends

- **WHEN** the owner unsubscribes, the subscription expires, the connector is revoked or access is lost
- **THEN** the forge stops sending events
- **AND** repeated removal by the owner succeeds even after the source has gone
