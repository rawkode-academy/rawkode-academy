## ADDED Requirements

### Requirement: Participants are set in the deployment configuration
The deployment configuration's `participants` SHALL decide which non-owners may participate: `"owners"` (the default) admits none, `"signed_in"` admits every signed-in person, and a list admits the accounts those identity references name. A participant SHALL also read, whatever `readers` says. At startup the forge SHALL log the participation mode in force.

#### Scenario: Upgraded forge stays closed
- **WHEN** a forge starts with a configuration that has `owners` but no `participants`
- **THEN** it logs that only owners participate, and a non-owner who signs in cannot open issues

#### Scenario: Visitor opens an issue
- **WHEN** `participants` is `"signed_in"` and a signed-in non-owner calls Issues' `create` tool
- **THEN** the issue is created with that person as its author

#### Scenario: Visitor comments
- **WHEN** `participants` is `"signed_in"` and a signed-in non-owner calls Issues' `comment` tool on an issue
- **THEN** the comment is added with that person as its author

### Requirement: Participants only call participate tools
Participating SHALL be limited to calls of tools and actions whose manifest declares `access: "participate"`, which the forge SHALL run with the participant as the viewer and actor. A participant SHALL NOT create, change or place groups or repositories, install or configure extensions, or call a tool declared `access: "write"`, and an access token a participant creates SHALL act with `read` only.

#### Scenario: Participant's token
- **WHEN** a participant creates a token with the `write` scope and calls Issues' `create` with it
- **THEN** the forge answers 403, because the token reads only

#### Scenario: Visitor closes an issue
- **WHEN** a participant calls Issues' `close` tool, declared `access: "write"`
- **THEN** the forge answers 403 and nothing changes

#### Scenario: Visitor creates a repository
- **WHEN** a participant calls `POST /-/api/tree {"kind": "repo", "slug": "mine"}`
- **THEN** the forge answers 403 and nothing is created

#### Scenario: Participant reads a private forge
- **WHEN** `readers` is `"owners"`, `participants` is `"signed_in"`, and a signed-in non-owner lists the tree
- **THEN** the tree is returned

#### Scenario: Listed participants
- **WHEN** `participants` is `["devnet:sub:carol"]` and another signed-in non-owner calls `create`
- **THEN** the forge answers 403

### Requirement: Participation is rate-limited
Participant calls of `participate` tools SHALL be rate-limited per account and across the forge, and a call beyond the limit SHALL answer 429 with `Retry-After` without reaching the extension. Owners SHALL NOT be limited.

#### Scenario: Flood of issues
- **WHEN** a participant sends more `create` calls at once than the burst allows
- **THEN** the calls beyond the burst answer 429 with `Retry-After` and create no issue

### Requirement: Only owners make changes beyond participation
Writes (extension `tool` and `act` calls of tools declared `access: "write"`) SHALL need an owner, as SHALL every change to the tree and to extensions. Creating groups, repositories, placements and subscribers SHALL need `admin` rights. The only writes a non-owner may make are those of `participate` tools by a participant.

#### Scenario: Reader creates a group
- **WHEN** a reader who is not an owner calls `POST /-/api/tree`
- **THEN** the forge answers 403 and creates nothing

## MODIFIED Requirements

### Requirement: What callers may do
Visitors SHALL be able to read `GET /-/api/me` and browse public repositories. Only owners and people with `repository.read` in the applied `access` policy MAY read a `private: true` repository, within their credential's limits. Readers may browse, render and run `read` tools. Participants may also run `participate` tools. Owners may use `write` tools within their token scopes.

#### Scenario: Read-only tool execution
- **WHEN** a reader calls a tool declared `access: "read"`
- **THEN** the tool cannot write or produce effects, and calls to other installations are limited to their read-only tools

#### Scenario: Private repository
- **WHEN** a visitor or a forge reader without permission for a private repository browses the tree
- **THEN** group and flat listings omit that repository and direct reads of its resources answer 404

#### Scenario: Public repository
- **WHEN** the applied configuration omits `private` or sets it to `false`
- **THEN** a visitor can browse that repository without signing in

#### Scenario: Person who is not an owner
- **WHEN** a signed-in reader who is not an owner calls an Issues tool that creates an issue
- **THEN** the forge answers 403 and nothing changes

#### Scenario: Reading
- **WHEN** a signed-in reader who is not an owner lists a group's children
- **THEN** the list is returned

#### Scenario: Reader using a read tool
- **WHEN** a signed-in reader who is not an owner calls Issues' `list` tool or Kanban's `board` tool (declared `access: "read"`)
- **THEN** the answer is returned, and a call of a tool not declared `access: "read"` (such as Kanban's `move`) answers 403 with the read-only explanation

#### Scenario: Non-owner on a private forge
- **WHEN** `readers` is unset or `"owners"` and a signed-in non-owner without participation rights lists a group's children
- **THEN** the list contains only public repositories and `GET /-/api/me` answers `rights: []`

#### Scenario: Non-owner on an open forge
- **WHEN** `readers` is `"signed_in"` and a signed-in person who is not an owner lists a group's children
- **THEN** the list is returned

#### Scenario: Ending one's own session without rights
- **WHEN** a signed-in person with `rights: []` ends their CLI session with `DELETE /-/api/sessions/current`
- **THEN** the session ends

#### Scenario: Write token
- **WHEN** an owner's token with scope `write` but not `admin` creates a group
- **THEN** the forge answers 403

### Requirement: The web UI shows read-only access
The web UI SHALL keep public repositories visible to visitors and sessions without forge read rights. Readers SHALL see a read-only notice and disabled or hidden write controls. Participants SHALL see a participation notice and may use participation controls. Only owners see controls to create groups or repositories. On a denied write the UI SHALL explain the caller's rights without showing the raw 403 response.

#### Scenario: Anonymous repository link
- **WHEN** a visitor opens a public repository URL
- **THEN** the UI preserves the URL and offers sign-in without requiring it

#### Scenario: Non-owner opens the issues page
- **WHEN** a signed-in person who is neither an owner nor a participant opens a repository's issues
- **THEN** there is no usable New issue button, the read-only notice is shown, and a forced write shows the read-only message rather than the raw 403 text

#### Scenario: Participant opens the issues page
- **WHEN** a participant opens a repository's issues
- **THEN** New issue and Comment work, no close, reopen or edit control shows, and the participant notice is shown

#### Scenario: Owner sees write controls
- **WHEN** an owner opens the same page
- **THEN** every control works and no read-only notice is shown

#### Scenario: Owner-only tree controls
- **WHEN** a participant opens a group
- **THEN** no control to create a group or repository shows, and an owner sees both

#### Scenario: Private forge page
- **WHEN** a signed-in person without forge read rights opens a public repository in a forge with restricted readership
- **THEN** the UI shows the public page without owner controls and hides private repositories they may not read

### Requirement: Readers are set in the deployment configuration
The deployment's `readers` setting SHALL control forge-wide reading. The default `"owners"` grants no additional access, `"signed_in"` admits every signed-in person and a list admits accounts matching the listed identity references. Participants SHALL also have forge read rights. The forge SHALL log the active mode at startup. Private repositories apply their own access check.

#### Scenario: Default private repository access
- **WHEN** a forge starts with `owners` and no `readers` or `participants`
- **THEN** it logs the owners-only read mode and grants no extra access to private repositories

#### Scenario: Upgraded forge stays private
- **WHEN** the operator upgrades a forge with `owners` and no additional access settings
- **THEN** only owners can read a private repository with no access grants

#### Scenario: Listed reader
- **WHEN** `readers` lists an account's provider and subject and the account signs in
- **THEN** it can read forge resources but receives no write access from that setting

#### Scenario: Stranger signs in to a private forge
- **WHEN** an account without read or participation rights signs in
- **THEN** it receives a session and no additional right to read the forge or its private repositories

### Requirement: Session writes come from the forge's own pages
A request authenticated by the session cookie with a method other than `GET` or `HEAD` SHALL be refused with 403 unless its `Origin` header is the origin of `TARTAN_PUBLIC_URL`, the browser-facing origin that serves the web UI and proxies `/-/` to the gateway. Requests authenticated by a bearer token SHALL not need it.

#### Scenario: Cross-site form
- **WHEN** another site posts a form to `/-/api/tree` with the person's cookie
- **THEN** the forge answers 403

#### Scenario: Misconfigured public URL
- **WHEN** a form POST to `/-/auth/login` arrives with an `Origin` other than that of `TARTAN_PUBLIC_URL`
- **THEN** the forge answers 403 with a message naming the expected origin and logs a warning

#### Scenario: Web UI behind the proxy
- **WHEN** the web UI at `TARTAN_PUBLIC_URL` sends a write through its proxy to the gateway with the person's cookie
- **THEN** the `Origin` check passes

### Requirement: Other signed-in people
The forge SHALL let people without forge read rights browse public repositories, use their own `/-/api/sessions` and `self` routes and read `GET /-/api/me` with `rights: []`. Forge-wide operations requiring read access SHALL answer 403. Direct repository access still follows the repository's applied policy.

#### Scenario: Forge-wide access
- **WHEN** a signed-in non-owner with no participation rights calls `GET /-/api/packages` on a forge with `readers: "owners"`
- **THEN** the forge answers 403 and `GET /-/api/me` answers `rights: []`

#### Scenario: Private forge
- **WHEN** a signed-in non-owner of a forge with `readers: "owners"` and `participants: "owners"` calls `GET /-/api/tree`
- **THEN** it returns public entries and `GET /-/api/me` reports `rights: []`

## REMOVED Requirements

### Requirement: Changes need an owner
**Reason**: Restated with the participant exception and the tree API.
**Migration**: See "Only owners make changes beyond participation".
