## Purpose

Give Klustered competitors a private team area and operators an administration interface for applications, seasons, brackets and matches.

## ADDED Requirements

### Requirement: Establish a synchronised identity

A username synchronisation error whose message contains "already assigned" SHALL stop the callback with 409 before creating the local session; other synchronisation errors return 502. A successful sync SHALL precede the KV and cookie writes.

#### Scenario: Existing registration conflicts

- **WHEN** the writer rejects the new username as already assigned
- **THEN** the callback explains the conflict and issues no new session

### Requirement: Enforce access at each interface

Unauthenticated protected pages SHALL redirect to sign-in. Team and invite POSTs without a user SHALL return 401. Administrative command handlers SHALL return 403 without the admin role.

#### Scenario: Anonymous deep link

- **WHEN** a visitor opens an invite page and then submits its API route without signing in
- **THEN** the page returns a 302 with a return path and the POST returns 401 without calling the writer

### Requirement: Bind invitations to the authenticated competitor

The join handler SHALL require a username and token, supply the user ID and a derived display name to the writer and redirect to the team page with 303 after success.

#### Scenario: Service refuses an invitation

- **WHEN** an authenticated competitor submits a token rejected by the writer
- **THEN** the command answers 400 without a successful team redirect

### Requirement: Resolve the actual match entry

A winning team SHALL map to a participating side with an entry. A solo result SHALL require an entry in that match. An edit omitting a side SHALL retain it while an explicit empty field can clear it.

#### Scenario: Team without an entry

- **WHEN** an admin selects a team assigned to a side whose bracket entry is absent
- **THEN** the form command rejects the winner without recording a result

#### Scenario: Schedule-only edit

- **WHEN** the operator submits a solo match edit with a valid status that omits the entry A and entry B fields
- **THEN** both existing entry IDs are retained

### Requirement: Validate the transfer window

The season transfer endpoint SHALL require both season IDs and parseable UTC season and bracket start values before calling the writer.

#### Scenario: Missing bracket time

- **WHEN** an admin supplies a season start date without a valid bracket start time
- **THEN** the endpoint returns 400 and sends no transfer command
