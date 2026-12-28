## Purpose

Demonstrate MCP discovery, tools, resources, prompts, notifications and confirmation using fictional incidents in a local Deno process.

## ADDED Requirements

### Requirement: Advertise capabilities by mode

Read-only mode SHALL offer list_incidents, get_incident and run_diagnostics. The normal mode SHALL also register open_incident, acknowledge_incident and resolve_incident.

#### Scenario: Read-only discovery

- **WHEN** the client discovers and lists tools over a fresh read-only stdio connection
- **THEN** three tools are advertised and none changes an incident

### Requirement: Record only an acknowledgement change

Acknowledging an open incident SHALL append to its timeline and announce a resource update only when the acknowledging name changes.

#### Scenario: Repeat a request

- **WHEN** the same name acknowledges the same open incident twice
- **THEN** the timeline contains one acknowledgement for the two calls

### Requirement: Require consent for a severe resolution

Resolving an open sev1 incident without a confirmation answer SHALL return an input request asking the user to confirm. The server SHALL only mark that incident resolved after an accepted affirmative answer.

#### Scenario: Question pending

- **WHEN** the client opens a sev1 incident and sends a resolution note without confirmation
- **THEN** the response requests confirm and a subsequent get still shows open

### Requirement: Limit HTTP access

The HTTP server SHALL apply local host and origin checks before routing and return 404 for an unmatched local path.

#### Scenario: Remote browser origin

- **WHEN** a loopback request to /mcp includes a nonlocal browser Origin
- **THEN** the server rejects the request before any tool runs

### Requirement: Bound authenticated reads and writes

In authenticated HTTP mode the server SHALL publish the protected resource metadata without authentication and require a read grant for the MCP route. Enabled incident mutations SHALL require the write scope.

#### Scenario: Metadata before a token

- **WHEN** a client retrieves the local protected resource metadata
- **THEN** the response names the MCP resource and the demo issuer

#### Scenario: Program client

- **WHEN** a client has only the read scope and asks to change an incident
- **THEN** the write scope is required before a mutation

### Requirement: Keep diagnostic state until completion or cancellation

A task-capable client using `--tasks` SHALL receive a working diagnostic task. A client without that extension SHALL receive the ordinary tool result. Lookup SHALL be confined to the original subject when authenticated.

#### Scenario: Cancel a diagnostic

- **WHEN** a client cancels a working diagnostic and then polls it
- **THEN** the returned status is `cancelled` and later completion cannot replace that state

#### Scenario: Expired process state

- **WHEN** a client asks about a task after the server restarted
- **THEN** the task cannot be found
