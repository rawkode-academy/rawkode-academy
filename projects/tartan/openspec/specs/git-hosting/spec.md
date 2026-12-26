# git-hosting Specification

## Purpose
Git repositories are hosted by walgit in an object store; the forge turns walgit's ref events into forge events.

## Requirements

### Requirement: Git over smart HTTP
Clients SHALL clone, fetch and push over smart HTTP at the repository's clone URL, and at the same URL without `.git`, with the same access rules. A person's push SHALL carry a Tartan access token or a Git token exchanged for their `tt` session, as the Basic password or a bearer; the `tt` session itself SHALL be refused. Anonymous reads are allowed only for public repositories.

#### Scenario: Round trip
- **WHEN** a client pushes `main`, creates and deletes a branch, and clones
- **THEN** the clone's `HEAD` is the last pushed commit

#### Scenario: A page named like a Git endpoint
- **WHEN** a browser opens the page of the repository `acme/info/refs` or `acme/git-upload-pack`
- **THEN** the forge answers the web interface, and Git still clones each at its own address

### Requirement: Git tokens for one repository
`POST /-/oauth/token` SHALL exchange a CLI session (RFC 8693) for a Git token bound to the repository whose clone URL is the `resource`, valid for five minutes, on a forge without MCP too. The token SHALL only read when the person may not push there, SHALL carry no administration unless its owner allowed pushes to that repository's `main`, SHALL be no credential for the forge's API, and SHALL end with the CLI session.

#### Scenario: Another repository
- **WHEN** a Git token for one repository is presented to another
- **THEN** the forge answers 403

#### Scenario: Signed out
- **WHEN** a person runs `tt logout` and a Git token of that session is presented
- **THEN** the forge answers 401 with a Basic challenge

### Requirement: The object store is the repository
Any walgit host pointed at the bucket SHALL serve the repository, including one with an empty cache.

#### Scenario: Fresh host
- **WHEN** a second walgit host with an empty cache serves a clone
- **THEN** the clone's `HEAD` is the last pushed commit

### Requirement: Ref events become forge events exactly once
The forge SHALL accept walgit's ref events only with a valid `X-Walgit-Signature` (HMAC-SHA256 of the body), SHALL append one `push.accepted` per walgit log entry and one `ref.updated` per ref update to the repository's log, and SHALL ignore repeats. Events for repositories the forge does not know SHALL be skipped.

#### Scenario: Bad signature
- **WHEN** `/-/hooks/git-host` receives a body with a wrong signature
- **THEN** it answers 401 and records nothing

#### Scenario: Repeated delivery
- **WHEN** the same batch arrives twice
- **THEN** each `push.accepted` and `ref.updated` is recorded once, in walgit's order

#### Scenario: A checkpoint races with webhook delivery
- **GIVEN** all checkpoint writers use the configured Walgit webhook
- **WHEN** a checkpoint is due before the bridge has saved the delivery position for a push
- **THEN** the push remains readable, including after failed delivery or before the first acknowledgement
- **AND** after successful delivery the bridge saves its position and the checkpoint can proceed without a further push

#### Scenario: Two bridges overlap during failover
- **GIVEN** another bridge has saved a newer delivery position
- **WHEN** a sweep reads that position with an older manifest or finishes an earlier delivery
- **THEN** the older sweep leaves the newer position and its storage version intact
- **AND** a sweep that finds the cursor ahead reports zero lag and sends no webhook

### Requirement: The forge reads pushed objects
The forge SHALL read the raw commit and tag objects a ref update introduced from the Git host over smart HTTP with the Git host token, and SHALL queue each update for signature checking in the same transaction that records its `ref.updated`, so no update is skipped across restarts.

#### Scenario: Restart before the check
- **WHEN** the forge stops after recording `ref.updated` but before checking its commits
- **THEN** the commits are checked after it starts again

#### Scenario: Raw bytes
- **WHEN** a pushed commit carries a `gpgsig` header
- **THEN** the forge checks the signature over the commit's exact bytes without that header

### Requirement: Pushes are not attributed to people
The Git host token SHALL remain the only push credential; `push.accepted`'s pusher SHALL stay the Git host principal, and attribution to a person SHALL come only from verified signatures.

#### Scenario: Pusher
- **WHEN** an owner pushes a signed commit
- **THEN** `push.accepted` names the Git host principal and `ref.signatures.checked` names the owner's DID
