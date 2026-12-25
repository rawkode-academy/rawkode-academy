## ADDED Requirements

### Requirement: Only operators can use the tools
The module SHALL belong to the scope `seo:read` and SHALL be for operators. A call without sign-in SHALL be refused, and a guest or host SHALL NOT see the tools whatever scope a client asks for.

#### Scenario: No sign-in
- **WHEN** the endpoint is called without a token
- **THEN** it is refused

#### Scenario: A guest signs in
- **WHEN** a guest of an episode connects
- **THEN** neither tool is listed

### Requirement: The credential is held by one Worker
The Google credential SHALL be a secret of `rawkode-tools-search-console`, which SHALL have no public route, and SHALL answer only its service binding. The key SHALL NOT appear in the repository, logs, errors or tool output.

#### Scenario: Worker URL
- **WHEN** a request reaches the Worker by any URL
- **THEN** there is no route, and only the binding from `rawkode-tools-mcp` can call it

#### Scenario: Logs after an error
- **WHEN** Google refuses a call
- **THEN** the logs and the answer hold no key, token or response body

### Requirement: The Worker signs in as a service account
The Worker SHALL sign a JWT with the service account's key, exchange it for an access token with the scope `webmasters.readonly` only, and reuse the token until shortly before it expires.

#### Scenario: Two calls close together
- **WHEN** two calls arrive within the token's lifetime
- **THEN** one exchange is made

### Requirement: Failures say what happened
A Google error SHALL come back as a message that names the cause and what to do, and SHALL NOT come back as empty rows. This covers a credential that is not configured, a service account without permission on the property, a property that doesn't exist, quota, and Google being unavailable.

#### Scenario: Missing permission
- **WHEN** the service account is not a user of the property
- **THEN** the answer is an error that says to add it in Search Console, not an empty list

#### Scenario: Not configured yet
- **WHEN** the secret has not been set
- **THEN** the answer says the Worker is not configured
